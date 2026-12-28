//! World state, the one-minute economic step, and catch-up.
//!
//! Need and life transitions are logged from the step. Those lines are not
//! read back into the world.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};

use glam::Vec2;
use serde::{Deserialize, Serialize};

use crate::economy::{
    daily_revenue_usd, daily_wages_usd, hotel_quality, is_tender_arrival, lng_room_kg,
    opening_food_kg, tender_invoice_usd, weekly_tender_order, HotelEconomy,
};
use crate::fittings::{cabin_fittings, FittingKind};
use crate::florida::{
    florida_civil_day, florida_minute_of_day, florida_week_monday, is_night_minute, CREW_COUNT,
    POPULATION, SLEEPERS_PER_BERTH,
};
use crate::geom::{polygon_centroid, shared_edge_span, EdgeSpan};
use crate::hull::point_in_polygon;
use crate::kinds::{Activity, Department, Good, PowerClass, RoomKind, Skill};
use crate::layout::build_ship;
use crate::processes::{
    harvest_yield_factor, heat_factor, heat_fatigue, hotel_quality_process, hotel_sewage_l,
    illness_due, lng_days, next_cabin_temp_c, sanitary_casualty, scarcity_index, spoil_fraction,
    tool_rate, workshop_wears_tools, CROP_STRESS_DAYS, DRINK_SEWAGE_L, ENGINE_REPAIR_METAL_KG,
    ENGINE_REPAIR_TOOLS_KG, LNG_BOILOFF_PER_DAY, STATION_KEEPING_KW, TOOL_WEAR_KG,
    WATER_STORE_CAP_L,
};
use crate::proto::format_unix_utc;
use crate::recipes::{is_sink, is_source, recipe, RecipeId};
use crate::support::{
    food_plant_scale, irrigation_l, kwh_for_step, living_hotel_water_l, watch_duty_minutes,
    water_plant_scale, CropStress, SupportPlant, EMERGENCY_KW, ENGINE_REPAIR_MINUTES,
    FISH_KG_PER_FISHER_DAY, HOTEL_BASE_KW, HOTEL_KW_PER_PERSON, HVAC_BASE_KW, HVAC_KW_PER_PERSON,
    HYDRO_CYCLE_DAYS, HYDRO_YIELD_KG_PER_M2, LNG_ENDOWMENT_KG, LNG_KG_PER_KWH, REFRIGERATION_KW,
    SEWAGE_FRACTION, WASTE_PLANT_KW, WASTE_TREAT_L_PER_MIN, WATER_PUMP_KW,
    WATER_TRANSFER_L_PER_MIN,
};

pub const STEP_SECONDS: i64 = 60;
pub const WALK_METRES_PER_SECOND: f32 = 1.3;
const WALK_PER_STEP: f32 = WALK_METRES_PER_SECOND * STEP_SECONDS as f32;
/// Auxiliary solar on the hotel bus. The main plant is the six dual-fuel sets.
pub const SOLAR_KW: f64 = 90.0;
const CLINIC_BASE_KWH: f64 = 0.03;
/// About 48 W/m² of grow lighting, expressed per minute.
const HYDRO_KWH_PER_M2: f64 = 0.0008;
const HYDRO_NUTRIENT_PER_M2: f64 = 0.01;
const MEAL_PORTION_KG: f64 = 0.45;
const HUNGER_RELIEF: f64 = 0.4;
const BREAD_BITE_KG: f64 = 0.25;
const STORED_BITE_KG: f64 = 0.20;
const FALLBACK_HUNGER_RELIEF: f64 = 0.25;
const DRINK_LITRES: f64 = 0.12;
const THIRST_RELIEF: f64 = 0.3;
/// Two positions closer than this are the same point.
const POINT_SHARE_M: f32 = 0.05;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct World {
    pub seed: u64,
    pub last_tick_unix: i64,
    pub solar_kw: f64,
    pub decks: Vec<Deck>,
    pub rooms: Vec<Room>,
    pub doors: Vec<Door>,
    pub stations: Vec<Station>,
    pub crew: Vec<CrewMember>,
    pub stocks: Vec<Stock>,
    pub jobs: Vec<Job>,
    pub crops: Vec<Crop>,
    pub next_job_id: u32,
    pub power: PowerReport,
    #[serde(default)]
    pub support: SupportPlant,
    #[serde(default)]
    pub economy: HotelEconomy,
    #[serde(default)]
    pub island: crate::island::Island,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Deck {
    pub index: u8,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Room {
    pub id: u32,
    pub deck: u8,
    pub kind: RoomKind,
    pub name: String,
    pub polygon: Vec<[f32; 2]>,
}

/// SOLAS door rating. A door between main vertical zones is A-60. Saved worlds
/// that omit the field load as class B.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DoorClass {
    #[default]
    B,
    #[serde(rename = "A-60")]
    A60,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Door {
    pub id: u32,
    pub from_room: u32,
    pub to_room: u32,
    #[serde(default)]
    pub class: DoorClass,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Station {
    pub id: u32,
    pub room_id: u32,
    pub recipe: Option<RecipeId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrewMember {
    pub id: u32,
    pub name: String,
    pub department: Department,
    pub skill: Skill,
    pub room_id: u32,
    pub x: f32,
    pub y: f32,
    pub deck: u8,
    pub hunger: f64,
    pub thirst: f64,
    pub fatigue: f64,
    pub health: f64,
    pub companionship: f64,
    pub activity: Activity,
    pub berth_id: u32,
    pub station_id: Option<u32>,
    pub watch_offset_min: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stock {
    pub room_id: u32,
    pub good: Good,
    pub qty: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: u32,
    pub station_id: u32,
    pub recipe: RecipeId,
    pub elapsed_seconds: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Crop {
    pub room_id: u32,
    pub progress_days: f64,
    pub area_m2: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PowerReport {
    pub supply_kwh: f64,
    pub demand_kwh: f64,
    pub clinic_demanded: f64,
    pub clinic_served: f64,
    pub galley_demanded: f64,
    pub galley_served: f64,
    pub hydro_demanded: f64,
    pub hydro_served: f64,
    pub desal_demanded: f64,
    pub desal_served: f64,
    #[serde(default)]
    pub hvac_demanded: f64,
    #[serde(default)]
    pub hvac_served: f64,
    #[serde(default)]
    pub hotel_demanded: f64,
    #[serde(default)]
    pub hotel_served: f64,
}

impl Default for PowerReport {
    fn default() -> Self {
        Self {
            supply_kwh: 0.0,
            demand_kwh: 0.0,
            clinic_demanded: 0.0,
            clinic_served: 0.0,
            galley_demanded: 0.0,
            galley_served: 0.0,
            hydro_demanded: 0.0,
            hydro_served: 0.0,
            desal_demanded: 0.0,
            desal_served: 0.0,
            hvac_demanded: 0.0,
            hvac_served: 0.0,
            hotel_demanded: 0.0,
            hotel_served: 0.0,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct MemoryStore {
    world: Option<World>,
}

impl MemoryStore {
    pub fn save(&mut self, world: &World) {
        self.world = Some(world.clone());
    }

    pub fn load(&self) -> Option<World> {
        self.world.clone()
    }
}

/// Greedy allocation. Earlier [`PowerClass`] values are served first.
pub fn allocate_power(supply_kwh: f64, demands: &[(PowerClass, f64)]) -> Vec<f64> {
    let mut order: Vec<usize> = (0..demands.len()).collect();
    order.sort_by(|&left, &right| {
        demands[left]
            .0
            .cmp(&demands[right].0)
            .then(left.cmp(&right))
    });
    let mut remaining = supply_kwh.max(0.0);
    let mut served = vec![0.0; demands.len()];
    for index in order {
        let ask = demands[index].1.max(0.0);
        let give = ask.min(remaining);
        served[index] = give;
        remaining -= give;
    }
    served
}

impl World {
    pub fn generate(seed: u64, last_tick_unix: i64) -> Result<Self, String> {
        let built = build_ship()?;
        let mut world = Self {
            seed,
            last_tick_unix,
            solar_kw: SOLAR_KW,
            decks: built.decks,
            rooms: built.rooms,
            doors: built.doors,
            stations: built.stations,
            crew: Vec::new(),
            stocks: Vec::new(),
            jobs: Vec::new(),
            crops: Vec::new(),
            next_job_id: 1,
            power: PowerReport::default(),
            support: SupportPlant::default(),
            economy: HotelEconomy::open(last_tick_unix),
            island: crate::island::Island::open(),
        };
        world.crops = world
            .rooms
            .iter()
            .filter(|room| room.kind == RoomKind::Hydroponics)
            .map(|room| Crop {
                room_id: room.id,
                progress_days: 0.0,
                area_m2: f64::from(crate::geom::polygon_area(&room.polygon)),
            })
            .collect();
        world.crew = muster(&world);
        world.endow();
        world.hydrate_support();
        world.hydrate_economy();
        world.hydrate_island();
        Ok(world)
    }

    /// Rebuild plant state and LNG stock for a save that predates the hotel plant.
    pub fn hydrate_support(&mut self) {
        if self.support.engines.is_empty() {
            self.support = SupportPlant::from_rooms(&self.rooms);
            if self.total(Good::LngKg) <= 0.0 {
                self.deposit(RoomKind::FuelStore, Good::LngKg, LNG_ENDOWMENT_KG);
            }
        }
        self.hydrate_processes();
    }

    /// Fill cabin air and scarcity on a save that predates the process state.
    pub fn hydrate_processes(&mut self) {
        if self.support.cabin_temp_c <= 0.0 {
            self.support.cabin_temp_c = crate::processes::CABIN_SETPOINT_C;
        }
        if self.support.scarcity_index <= 0.0 {
            self.support.scarcity_index = 1.0;
        }
        if self.support.crop_stress.is_empty() {
            self.support.crop_stress = self
                .crops
                .iter()
                .map(|crop| CropStress {
                    room_id: crop.room_id,
                    stress_days: 0.0,
                })
                .collect();
        }
    }

    /// Seed the hotel account for a save that predates cash and the weekly tender.
    pub fn hydrate_economy(&mut self) {
        self.economy.hydrate(self.last_tick_unix);
    }

    /// Place the island for a save that predates the 10 km supply island.
    pub fn hydrate_island(&mut self) {
        self.island.hydrate();
    }

    /// Replace the roster with the current 10,000-person muster, keeping rooms and stocks.
    pub fn remuster(&mut self) {
        self.crew = muster(self);
    }

    pub fn supply_kwh(&self) -> f64 {
        kwh_for_step(self.hotel_supply_kw())
    }

    fn hotel_supply_kw(&self) -> f64 {
        let solar = self.solar_kw.max(0.0);
        if self.support.emergency_online || !self.support.switchgear_ok {
            EMERGENCY_KW + solar
        } else {
            self.support.available_main_kw() + solar
        }
    }

    /// Advance every missed minute up to `now_unix`. A partial minute waits.
    pub fn catch_up_to(&mut self, now_unix: i64) {
        if now_unix <= self.last_tick_unix {
            return;
        }
        let steps = (now_unix - self.last_tick_unix) / STEP_SECONDS;
        for _ in 0..steps {
            self.step();
        }
    }

    pub fn step(&mut self) {
        self.last_tick_unix += STEP_SECONDS;
        let minute = minute_of_day(self.last_tick_unix);
        self.tick_needs(minute);
        self.tick_clinic(minute);
        self.tick_support_casualties(minute);
        let hydro_fraction = self.tick_power_and_jobs(minute);
        self.tick_support_services(minute);
        self.tick_hydro(minute, hydro_fraction);
        self.tick_fishing(minute);
        self.tick_wear(minute);
        self.tick_processes(minute);
        self.tick_economy(minute);
        self.hydrate_island();
        self.island.tick_minute();
        self.tick_movement(minute);
    }

    pub fn total(&self, good: Good) -> f64 {
        self.stocks
            .iter()
            .filter(|stock| stock.good == good)
            .map(|stock| stock.qty)
            .sum()
    }

    pub fn first_room(&self, kind: RoomKind) -> Option<u32> {
        self.rooms
            .iter()
            .find(|room| room.kind == kind)
            .map(|room| room.id)
    }

    /// Nearest room of `kind` by door-graph hops. A tie keeps the lower room id.
    /// Unreachable rooms fall back to [`Self::first_room`].
    #[cfg(test)]
    fn nearest_room(&self, adj: &[Vec<u32>], from: u32, kind: RoomKind) -> Option<u32> {
        let distances = hop_distances(adj, from);
        self.nearest_room_from(&distances, kind)
    }

    fn nearest_room_from(&self, distances: &[u16], kind: RoomKind) -> Option<u32> {
        let mut best: Option<(u32, u32)> = None;
        for room in &self.rooms {
            if room.kind != kind {
                continue;
            }
            let Some(distance) = hop_of(distances, room.id) else {
                continue;
            };
            let closer = best.is_none_or(|(best_distance, best_id)| {
                distance < best_distance || (distance == best_distance && room.id < best_id)
            });
            if closer {
                best = Some((distance, room.id));
            }
        }
        best.map(|(_, id)| id).or_else(|| self.first_room(kind))
    }

    /// Nearest clinic or emergency centre. A tie keeps the lower room id.
    fn nearest_treatment_from(&self, distances: &[u16]) -> Option<u32> {
        let mut best: Option<(u32, u32)> = None;
        for room in &self.rooms {
            if !room.kind.treats_patients() {
                continue;
            }
            let Some(distance) = hop_of(distances, room.id) else {
                continue;
            };
            let closer = best.is_none_or(|(best_distance, best_id)| {
                distance < best_distance || (distance == best_distance && room.id < best_id)
            });
            if closer {
                best = Some((distance, room.id));
            }
        }
        best.map(|(_, id)| id).or_else(|| {
            self.rooms
                .iter()
                .find(|room| room.kind.treats_patients())
                .map(|room| room.id)
        })
    }

    fn endow(&mut self) {
        let scale = POPULATION as f64 / CREW_COUNT as f64;
        let food = opening_food_kg();
        self.deposit(RoomKind::DryStore, Good::FlourKg, food.flour);
        self.deposit(RoomKind::DryStore, Good::SaltKg, food.salt);
        self.deposit(RoomKind::DryStore, Good::YeastKg, food.yeast);
        self.deposit(RoomKind::DryStore, Good::FibreKg, 250.0);
        self.deposit(RoomKind::Bakery, Good::BreadKg, food.bread);
        self.deposit(RoomKind::ColdStore, Good::VegetablesKg, food.vegetables);
        self.deposit(RoomKind::ColdStore, Good::FishKg, food.fish);
        let messes = self.rooms_of(RoomKind::Mess);
        if !messes.is_empty() {
            let share = food.meals / messes.len() as f64;
            for room_id in messes {
                self.add_stock(room_id, Good::MealKg, share);
            }
        }
        self.deposit(RoomKind::WaterStore, Good::WaterL, 30_000.0 * scale);
        self.deposit(RoomKind::TimberStore, Good::TimberKg, 2500.0);
        self.deposit(RoomKind::Carpentry, Good::PlankKg, 300.0);
        self.deposit(RoomKind::Carpentry, Good::ToolKg, 40.0);
        self.deposit(RoomKind::MetalStore, Good::MetalKg, 900.0);
        self.deposit(RoomKind::MetalStore, Good::ScrapKg, 250.0);
        self.deposit(RoomKind::Sewing, Good::ClothKg, 100.0);
        self.deposit(RoomKind::Sewing, Good::GarmentKg, 400.0);
        self.deposit(RoomKind::Clinic, Good::MedicalKg, food.medical);
        self.deposit(
            RoomKind::Hydroponics,
            Good::NutrientKg,
            400.0 * self.food_plant_scale(),
        );
        self.deposit(
            RoomKind::WasteTreatment,
            Good::CompostKg,
            150.0 * self.food_plant_scale(),
        );
        self.deposit(RoomKind::FuelStore, Good::LngKg, LNG_ENDOWMENT_KG);
    }

    fn deposit(&mut self, kind: RoomKind, good: Good, qty: f64) {
        let Some(room_id) = self.first_room(kind) else {
            return;
        };
        self.add_stock(room_id, good, qty);
    }

    fn add_stock(&mut self, room_id: u32, good: Good, qty: f64) {
        if qty <= 0.0 || is_sink(good) {
            return;
        }
        let qty = self.capped_add(room_id, good, qty);
        if qty <= 0.0 {
            return;
        }
        if let Some(stock) = self
            .stocks
            .iter_mut()
            .find(|stock| stock.room_id == room_id && stock.good == good)
        {
            stock.qty += qty;
            return;
        }
        self.stocks.push(Stock { room_id, good, qty });
    }

    /// Fresh-water tanks and LNG tanks respect capacity. Other goods stay uncapped.
    /// Water still in a desalination room does not count against the tank cap.
    fn capped_add(&self, room_id: u32, good: Good, qty: f64) -> f64 {
        match good {
            Good::WaterL if self.room_kind(room_id) == Some(RoomKind::WaterStore) => {
                let room = (WATER_STORE_CAP_L - self.water_in_stores()).max(0.0);
                qty.min(room)
            }
            Good::LngKg => {
                let room = (LNG_ENDOWMENT_KG - self.total(Good::LngKg)).max(0.0);
                qty.min(room)
            }
            _ => qty,
        }
    }

    fn water_in_stores(&self) -> f64 {
        let stores: Vec<u32> = self.rooms_of(RoomKind::WaterStore);
        self.stocks
            .iter()
            .filter(|stock| stock.good == Good::WaterL && stores.contains(&stock.room_id))
            .map(|stock| stock.qty)
            .sum()
    }

    fn room_kind(&self, room_id: u32) -> Option<RoomKind> {
        self.rooms
            .iter()
            .find(|room| room.id == room_id)
            .map(|room| room.kind)
    }

    fn take_good(&mut self, good: Good, qty: f64) -> bool {
        let rooms: Vec<u32> = self.rooms.iter().map(|room| room.id).collect();
        self.take_from_rooms(&rooms, good, qty)
    }

    fn take_from_rooms(&mut self, rooms: &[u32], good: Good, qty: f64) -> bool {
        if is_source(good) || qty <= 0.0 {
            return true;
        }
        let available: f64 = self
            .stocks
            .iter()
            .filter(|stock| stock.good == good && rooms.contains(&stock.room_id))
            .map(|stock| stock.qty)
            .sum();
        if available + 1e-9 < qty {
            return false;
        }
        let mut left = qty;
        for stock in &mut self.stocks {
            if stock.good != good || !rooms.contains(&stock.room_id) || left <= 0.0 {
                continue;
            }
            let delta = stock.qty.min(left);
            stock.qty -= delta;
            left -= delta;
        }
        true
    }

    fn can_afford(&self, inputs: &[(Good, f64)]) -> bool {
        inputs
            .iter()
            .all(|(good, qty)| is_source(*good) || self.total(*good) + 1e-9 >= *qty)
    }

    fn consume_inputs(&mut self, inputs: &[(Good, f64)]) {
        for (good, qty) in inputs {
            if is_source(*good) {
                continue;
            }
            let _ = self.take_good(*good, *qty);
        }
    }

    fn tick_needs(&mut self, minute: u32) {
        let living_here = self.living_by_room();
        let crew_count = self.crew.len();
        let cabin_temp_c = self.support.cabin_temp_c;
        let mut notes = Vec::new();
        for (index, crew) in self.crew.iter_mut().enumerate() {
            if !is_alive(crew) {
                continue;
            }
            let hunger_before = crew.hunger;
            let thirst_before = crew.thirst;
            let health_before = crew.health;
            let activity_before = crew.activity;
            let companionship_before = crew.companionship;
            let room_id = crew.room_id;
            crew.hunger = (crew.hunger + 1.0 / 1440.0).min(1.5);
            crew.thirst = (crew.thirst + 1.0 / 1440.0).min(1.5);
            if crew.hunger > 0.85 {
                crew.health = (crew.health - 0.02 / 1440.0).max(0.0);
            }
            if crew.thirst > 0.85 {
                crew.health = (crew.health - 0.03 / 1440.0).max(0.0);
            }
            if health_before > 0.0 {
                let with_company = living_here.get(room_id as usize).copied().unwrap_or(0) >= 2;
                crew.companionship = if with_company {
                    (companionship_before - 1.0 / 480.0).max(0.0)
                } else {
                    (companionship_before + 1.0 / 1440.0).min(1.5)
                };
            }
            if on_duty(crew, minute) {
                crew.fatigue = (crew.fatigue + 1.0 / 480.0 + heat_fatigue(cabin_temp_c)).min(1.0);
                if crew.activity != Activity::Eating && crew.activity != Activity::Treating {
                    crew.activity = Activity::Working;
                }
            } else if crew.room_id == crew.berth_id {
                let recovery = if companionship_before > 0.8 {
                    0.5 / 480.0
                } else {
                    1.0 / 480.0
                };
                crew.fatigue = (crew.fatigue - recovery).max(0.0);
                crew.activity = Activity::Sleeping;
            } else {
                crew.activity = Activity::OffWatch;
            }
            if hunger_before <= 0.85 && crew.hunger > 0.85 {
                notes.push((
                    index,
                    LifeEvent::Starving,
                    "hunger rose above 0.85; health falls while it stays there".to_string(),
                ));
            }
            if thirst_before <= 0.85 && crew.thirst > 0.85 {
                notes.push((
                    index,
                    LifeEvent::Dehydrated,
                    "thirst rose above 0.85; health falls while it stays there".to_string(),
                ));
            }
            if health_before >= 0.55 && crew.health < 0.55 {
                let (prose, token) =
                    harm_cause(crew.hunger, crew.thirst).unwrap_or(("no hunger or thirst", "none"));
                notes.push((
                    index,
                    LifeEvent::Critical,
                    format!("health fell below 0.55 from {prose}; cause=\"{token}\""),
                ));
            }
            if health_before > 0.0 && crew.health <= 0.0 {
                let detail = match harm_cause(crew.hunger, crew.thirst) {
                    Some((prose, token)) => format!(
                        "died from {prose}; health reached 0; crew member stays aboard; cause=\"{token}\""
                    ),
                    None => "health reached 0 with no hunger or thirst damage; crew member stays aboard; cause=\"none\"".to_string(),
                };
                notes.push((index, LifeEvent::Died, detail));
            }
            if activity_before != Activity::Sleeping && crew.activity == Activity::Sleeping {
                notes.push((
                    index,
                    LifeEvent::Asleep,
                    format!("fell asleep in berth; was {}", activity_before.label()),
                ));
            }
            if activity_before == Activity::Sleeping && crew.activity != Activity::Sleeping {
                notes.push((
                    index,
                    LifeEvent::Awoke,
                    format!("woke; now {}", crew.activity.label()),
                ));
            }
        }
        for (index, event, detail) in notes {
            self.log_life(index, event, &detail);
        }
        let dining: HashSet<u32> = self.dining_rooms().into_iter().collect();
        let cold_stores = self.rooms_of(RoomKind::ColdStore);
        let water_rooms: HashSet<u32> = self.rooms_of(RoomKind::WaterStore).into_iter().collect();
        let meals_before = self.total(Good::MealKg);
        let water_before = self.total(Good::WaterL);
        let mut missed_meals = 0u32;
        for index in 0..crew_count {
            if !is_alive(&self.crew[index]) {
                continue;
            }
            let room_id = self.crew[index].room_id;
            let in_dining = dining.contains(&room_id);
            if self.crew[index].hunger >= 0.5 && in_dining {
                if let Some((qty, relief, food)) = self.take_bite(room_id, &cold_stores) {
                    self.log_bite(index, qty, relief, food);
                } else {
                    missed_meals += 1;
                }
            }
            let standing_at_water = water_rooms.contains(&room_id);
            if self.crew[index].thirst >= 0.35
                && standing_at_water
                && self.take_from_rooms(&[room_id], Good::WaterL, DRINK_LITRES)
            {
                if let Some(plant) = self.first_room(RoomKind::WasteTreatment) {
                    self.add_stock(plant, Good::WastewaterL, DRINK_SEWAGE_L);
                }
                let thirst_before = self.crew[index].thirst;
                self.crew[index].thirst = (thirst_before - THIRST_RELIEF).max(0.0);
                let thirst_after = self.crew[index].thirst;
                self.log_life(
                    index,
                    LifeEvent::Drank,
                    &format!(
                        "drank {DRINK_LITRES:.2} L of water; thirst {thirst_before:.3} -> {thirst_after:.3}"
                    ),
                );
                if thirst_before > 0.85 && thirst_after <= 0.85 {
                    self.log_life(
                        index,
                        LifeEvent::ThirstEased,
                        "thirst fell to 0.85 or below after drinking",
                    );
                }
            }
        }
        let meals_after = self.total(Good::MealKg);
        if meals_before + 1e-9 >= MEAL_PORTION_KG && meals_after + 1e-9 < MEAL_PORTION_KG {
            self.log_ship(
                LifeEvent::MealsExhausted,
                &format!(
                    "meal stock fell below one {MEAL_PORTION_KG:.2} kg portion; {missed_meals} crew missed a meal"
                ),
            );
        }
        let water_after = self.total(Good::WaterL);
        if water_before + 1e-9 >= DRINK_LITRES && water_after + 1e-9 < DRINK_LITRES {
            self.log_ship(
                LifeEvent::WaterExhausted,
                &format!("fresh water fell below one {DRINK_LITRES:.2} L drink"),
            );
        }
    }

    fn tick_clinic(&mut self, minute: u32) {
        let medical_before = self.total(Good::MedicalKg);
        let crew_count = self.crew.len();
        for index in 0..crew_count {
            let room_id = self.crew[index].room_id;
            let health_before = self.crew[index].health;
            let in_clinic = self
                .rooms
                .get(room_id as usize)
                .is_some_and(|room| room.kind.treats_patients());
            if !in_clinic
                || health_before <= 0.0
                || health_before >= 0.55
                || !self.medic_on_duty(room_id, minute)
            {
                continue;
            }
            if self.take_good(Good::MedicalKg, 0.02) {
                self.crew[index].health = (health_before + 0.05).min(1.0);
                self.crew[index].activity = Activity::Treating;
                self.log_life(
                    index,
                    LifeEvent::Treated,
                    &format!("treatment raised health from {health_before:.3}"),
                );
            }
        }
        let medical_after = self.total(Good::MedicalKg);
        if medical_before + 1e-9 >= 0.02 && medical_after + 1e-9 < 0.02 {
            self.log_ship(
                LifeEvent::MedicalExhausted,
                "medical supplies fell below one 0.02 kg treatment",
            );
        }
    }

    fn tick_support_casualties(&mut self, minute: u32) {
        self.support.maybe_trip(self.seed, self.last_tick_unix);
        if !self.support.switchgear_ok && self.engineering_watch_in_electrical(minute) {
            self.support.switchgear_ok = true;
        }
        if !self.support.hvac_ok && self.engineering_watch_aboard(minute) {
            self.support.hvac_ok = true;
        }
        let engine_rooms: Vec<u32> = self
            .support
            .engines
            .iter()
            .map(|engine| engine.room_id)
            .collect();
        for (index, room_id) in engine_rooms.into_iter().enumerate() {
            if !self.support.engines[index].tripped {
                continue;
            }
            if self.engineering_watch_in_room(room_id, minute) && self.take_engine_repair_parts() {
                self.support.engines[index].repair_minutes += 1;
                if self.support.engines[index].repair_minutes >= ENGINE_REPAIR_MINUTES {
                    self.support.engines[index].tripped = false;
                    self.support.engines[index].repair_minutes = 0;
                }
            }
        }
    }

    fn tick_support_services(&mut self, minute: u32) {
        let living = self.crew.iter().filter(|crew| is_alive(crew)).count();
        let hotel_l = living_hotel_water_l(living);
        let drawn = self.take_up_to(Good::WaterL, hotel_l);
        if drawn > 0.0 {
            if let Some(room_id) = self.first_room(RoomKind::WasteTreatment) {
                self.add_stock(
                    room_id,
                    Good::WastewaterL,
                    hotel_sewage_l(drawn) * SEWAGE_FRACTION,
                );
            }
        }
        self.collect_wastewater();
        let pumps = fraction(self.power.hotel_served, self.power.hotel_demanded);
        if pumps > 0.0 {
            self.distribute_fresh_water(WATER_TRANSFER_L_PER_MIN * water_plant_scale() * pumps);
        }
        if self.waste_plant_running(minute) {
            self.take_up_to(
                Good::WastewaterL,
                WASTE_TREAT_L_PER_MIN * water_plant_scale(),
            );
        }
        self.tick_illness();
    }

    /// Returns the hydroponic power fraction for this minute (1 when there is no load).
    fn tick_power_and_jobs(&mut self, minute: u32) -> f64 {
        let mut demands: Vec<(PowerClass, f64)> = Vec::new();
        let mut tags: Vec<DemandTag> = Vec::new();

        demands.push((PowerClass::Clinic, CLINIC_BASE_KWH));
        tags.push(DemandTag::ClinicBase);

        let living = self.crew.iter().filter(|crew| is_alive(crew)).count();
        let engines_online = self
            .support
            .engines
            .iter()
            .filter(|engine| engine.online && !engine.tripped)
            .count();
        let engine_heat_kw = engines_online as f64 * crate::processes::ENGINE_HEAT_KW;
        let hvac_kw = if self.support.hvac_ok {
            HVAC_BASE_KW + HVAC_KW_PER_PERSON * living as f64 + engine_heat_kw
        } else {
            HVAC_BASE_KW * 0.15
        };
        demands.push((PowerClass::Hvac, kwh_for_step(hvac_kw)));
        tags.push(DemandTag::Hvac);

        let hotel_kw = HOTEL_BASE_KW
            + HOTEL_KW_PER_PERSON * living as f64
            + REFRIGERATION_KW
            + WATER_PUMP_KW
            + STATION_KEEPING_KW
            + if self
                .rooms
                .iter()
                .any(|room| room.kind == RoomKind::WasteTreatment)
            {
                WASTE_PLANT_KW
            } else {
                0.0
            };
        demands.push((PowerClass::Hotel, kwh_for_step(hotel_kw)));
        tags.push(DemandTag::Hotel);

        let hydro_kwh: f64 = self
            .crops
            .iter()
            .map(|crop| crop.area_m2 * HYDRO_KWH_PER_M2)
            .sum();
        if hydro_kwh > 0.0 {
            demands.push((PowerClass::Hydroponics, hydro_kwh));
            tags.push(DemandTag::Hydro);
        }

        let station_count = self.stations.len();
        for index in 0..station_count {
            let Some(recipe_id) = self.stations[index].recipe else {
                continue;
            };
            let spec = recipe(recipe_id);
            let station_id = self.stations[index].id;
            let running = self.jobs.iter().any(|job| job.station_id == station_id);
            let rate = self.work_rate(station_id, recipe_id, minute);
            if !running
                && (rate <= 0.0
                    || !self.can_afford(&self.scaled_recipe_pairs(recipe_id, spec.inputs)))
            {
                continue;
            }
            let mut per_step = spec.energy_kwh * (STEP_SECONDS as f64) / spec.duration_seconds;
            per_step *= self.recipe_scale(recipe_id);
            demands.push((spec.power, per_step));
            tags.push(DemandTag::Station(index));
        }

        let demand_kwh: f64 = demands.iter().map(|(_, kwh)| *kwh).sum();
        self.support.dispatch(
            demand_kwh * 3600.0 / STEP_SECONDS as f64,
            self.total(Good::LngKg),
        );
        let supply = self.supply_kwh();
        let served = allocate_power(supply, &demands);
        let served_kwh: f64 = served.iter().sum();
        let solar_kwh = kwh_for_step(self.solar_kw.max(0.0));
        self.burn_lng((served_kwh - solar_kwh).max(0.0));
        self.power = PowerReport {
            supply_kwh: json_kwh(supply),
            demand_kwh: json_kwh(demand_kwh),
            clinic_demanded: json_kwh(class_sum(&demands, PowerClass::Clinic)),
            clinic_served: json_kwh(class_served(&demands, &served, PowerClass::Clinic)),
            galley_demanded: json_kwh(class_sum(&demands, PowerClass::Galley)),
            galley_served: json_kwh(class_served(&demands, &served, PowerClass::Galley)),
            hydro_demanded: json_kwh(class_sum(&demands, PowerClass::Hydroponics)),
            hydro_served: json_kwh(class_served(&demands, &served, PowerClass::Hydroponics)),
            desal_demanded: json_kwh(class_sum(&demands, PowerClass::Desalination)),
            desal_served: json_kwh(class_served(&demands, &served, PowerClass::Desalination)),
            hvac_demanded: json_kwh(class_sum(&demands, PowerClass::Hvac)),
            hvac_served: json_kwh(class_served(&demands, &served, PowerClass::Hvac)),
            hotel_demanded: json_kwh(class_sum(&demands, PowerClass::Hotel)),
            hotel_served: json_kwh(class_served(&demands, &served, PowerClass::Hotel)),
        };

        let hvac_fraction = fraction(self.power.hvac_served, self.power.hvac_demanded);
        let mut hydro_fraction = 1.0;
        for (index, tag) in tags.iter().enumerate() {
            let fraction = if demands[index].1 <= 1e-12 {
                1.0
            } else {
                served[index] / demands[index].1
            };
            match tag {
                DemandTag::ClinicBase | DemandTag::Hvac | DemandTag::Hotel => {}
                DemandTag::Hydro => hydro_fraction = fraction * hvac_fraction,
                DemandTag::Station(station_index) => {
                    self.advance_station(*station_index, minute, fraction);
                }
            }
        }
        let served_hvac = fraction(self.power.hvac_served, self.power.hvac_demanded);
        let living_now = self.crew.iter().filter(|crew| is_alive(crew)).count();
        let engines_now = self
            .support
            .engines
            .iter()
            .filter(|engine| engine.online && !engine.tripped)
            .count();
        self.support.cabin_temp_c = next_cabin_temp_c(
            self.support.cabin_temp_c,
            if self.support.hvac_ok {
                served_hvac
            } else {
                0.0
            },
            living_now,
            engines_now,
        );
        self.support.labor_minutes_today += self.staffed_labor_minutes(minute);
        hydro_fraction
    }

    fn burn_lng(&mut self, generated_kwh: f64) {
        if self.support.emergency_online && self.support.available_main_kw() <= 1e-9 {
            return;
        }
        let burn = generated_kwh.max(0.0) * LNG_KG_PER_KWH;
        let taken = self.take_up_to(Good::LngKg, burn);
        self.support.lng_burned_today_kg += taken;
    }

    fn collect_wastewater(&mut self) {
        let Some(plant) = self.first_room(RoomKind::WasteTreatment) else {
            return;
        };
        let rooms: Vec<u32> = self
            .stocks
            .iter()
            .filter(|stock| {
                stock.good == Good::WastewaterL && stock.room_id != plant && stock.qty > 0.0
            })
            .map(|stock| stock.room_id)
            .collect();
        for room_id in rooms {
            let qty = self.room_qty(room_id, Good::WastewaterL);
            if qty <= 0.0 {
                continue;
            }
            if self.take_from_rooms(&[room_id], Good::WastewaterL, qty) {
                self.add_stock(plant, Good::WastewaterL, qty);
            }
        }
    }

    fn distribute_fresh_water(&mut self, limit_l: f64) {
        let Some(store) = self.first_room(RoomKind::WaterStore) else {
            return;
        };
        let desal_rooms = self.rooms_of(RoomKind::Desalination);
        let mut left = limit_l;
        for room_id in desal_rooms {
            if left <= 1e-9 {
                break;
            }
            let room_left = (WATER_STORE_CAP_L - self.water_in_stores()).max(0.0);
            if room_left <= 1e-9 {
                break;
            }
            let qty = self
                .room_qty(room_id, Good::WaterL)
                .min(left)
                .min(room_left);
            if qty <= 0.0 {
                continue;
            }
            if self.take_from_rooms(&[room_id], Good::WaterL, qty) {
                self.add_stock(store, Good::WaterL, qty);
                left -= qty;
            }
        }
    }

    fn waste_plant_running(&self, minute: u32) -> bool {
        let hotel = fraction(self.power.hotel_served, self.power.hotel_demanded);
        if hotel <= 0.0 {
            return false;
        }
        self.rooms
            .iter()
            .any(|room| room.kind == RoomKind::WasteTreatment && self.room_staffed(room.id, minute))
    }

    fn engineering_watch_aboard(&self, minute: u32) -> bool {
        self.crew.iter().any(|crew| {
            is_alive(crew)
                && crew.department == Department::Engineering
                && working_now(crew.station_id, crew.watch_offset_min, minute)
                && self.rooms.get(crew.room_id as usize).is_some_and(|room| {
                    matches!(room.kind, RoomKind::Engineering | RoomKind::Electrical)
                })
        })
    }

    fn engineering_watch_in_electrical(&self, minute: u32) -> bool {
        self.crew.iter().any(|crew| {
            is_alive(crew)
                && crew.department == Department::Engineering
                && working_now(crew.station_id, crew.watch_offset_min, minute)
                && self
                    .rooms
                    .get(crew.room_id as usize)
                    .is_some_and(|room| room.kind == RoomKind::Electrical)
        })
    }

    fn engineering_watch_in_room(&self, room_id: u32, minute: u32) -> bool {
        self.crew.iter().any(|crew| {
            is_alive(crew)
                && crew.department == Department::Engineering
                && crew.room_id == room_id
                && working_now(crew.station_id, crew.watch_offset_min, minute)
        })
    }

    fn take_up_to(&mut self, good: Good, qty: f64) -> f64 {
        if qty <= 0.0 {
            return 0.0;
        }
        let available = self.total(good);
        let take = available.min(qty);
        if take <= 0.0 {
            return 0.0;
        }
        if self.take_good(good, take) {
            take
        } else {
            0.0
        }
    }

    fn advance_station(&mut self, station_index: usize, minute: u32, fraction: f64) {
        let station_id = self.stations[station_index].id;
        let Some(recipe_id) = self.stations[station_index].recipe else {
            return;
        };
        let spec = recipe(recipe_id);
        let rate = if self.station_staffed(station_id, minute) {
            self.work_rate(station_id, recipe_id, minute)
        } else {
            0.0
        };
        if rate > 0.0 {
            self.mark_watch_activity(station_id, recipe_id, minute);
        }
        let gain = if fraction <= 0.0 {
            0.0
        } else {
            (STEP_SECONDS as f64) * fraction * rate
        };
        let existing = self
            .jobs
            .iter()
            .position(|job| job.station_id == station_id);
        if let Some(job_index) = existing {
            if gain <= 0.0 {
                return;
            }
            self.jobs[job_index].elapsed_seconds += gain;
            if self.jobs[job_index].elapsed_seconds + 1e-9 >= spec.duration_seconds {
                let room_id = self.stations[station_index].room_id;
                self.finish_recipe(room_id, recipe_id);
                self.jobs.remove(job_index);
            }
            return;
        }
        let inputs = self.scaled_recipe_pairs(recipe_id, spec.inputs);
        if gain <= 0.0 || !self.can_afford(&inputs) {
            return;
        }
        self.consume_inputs(&inputs);
        if gain + 1e-9 >= spec.duration_seconds {
            let room_id = self.stations[station_index].room_id;
            self.finish_recipe(room_id, recipe_id);
            return;
        }
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.jobs.push(Job {
            id,
            station_id,
            recipe: recipe_id,
            elapsed_seconds: gain,
        });
    }

    fn skill_matches(recipe_id: RecipeId, skill: Skill) -> bool {
        match recipe_id {
            RecipeId::BakeBread => skill == Skill::Baking,
            RecipeId::CookMeal => skill == Skill::Cooking,
            RecipeId::Desalinate | RecipeId::RecycleMetal | RecipeId::CompostNutrients => {
                skill == Skill::Engineering
            }
            RecipeId::SpinCloth | RecipeId::SewGarment => skill == Skill::Sewing,
            RecipeId::SawPlanks | RecipeId::RepairTools => skill == Skill::Carpentry,
            RecipeId::ForgeFitting => skill == Skill::Metalwork,
            RecipeId::WashClothes => skill == Skill::General,
        }
    }

    fn work_rate(&self, station_id: u32, recipe_id: RecipeId, minute: u32) -> f64 {
        let Some(station) = self.stations.get(station_id as usize) else {
            return 0.0;
        };
        let hands: f64 = self
            .crew
            .iter()
            .filter(|crew| {
                crew.health > 0.0
                    && crew.station_id == Some(station_id)
                    && crew.room_id == station.room_id
                    && working_now(crew.station_id, crew.watch_offset_min, minute)
            })
            .map(|crew| Self::hand_rate(recipe_id, crew))
            .sum();
        hands
            * heat_factor(self.support.cabin_temp_c)
            * tool_rate(self.total(Good::ToolKg), recipe_id)
    }

    fn hand_rate(recipe_id: RecipeId, crew: &CrewMember) -> f64 {
        let matched = if Self::skill_matches(recipe_id, crew.skill) {
            1.0
        } else {
            0.5
        };
        let rested = if crew.fatigue >= 1.0 { 0.5 } else { 1.0 };
        let healthy = if crew.health < 0.55 { 0.5 } else { 1.0 };
        matched * rested * healthy
    }

    fn mark_watch_activity(&mut self, station_id: u32, recipe_id: RecipeId, minute: u32) {
        let Some(room_id) = self
            .stations
            .get(station_id as usize)
            .map(|station| station.room_id)
        else {
            return;
        };
        let activity = match recipe_id {
            RecipeId::CookMeal | RecipeId::BakeBread => Activity::Cooking,
            RecipeId::Desalinate
            | RecipeId::RecycleMetal
            | RecipeId::CompostNutrients
            | RecipeId::SpinCloth
            | RecipeId::SewGarment
            | RecipeId::SawPlanks
            | RecipeId::RepairTools
            | RecipeId::ForgeFitting
            | RecipeId::WashClothes => Activity::Working,
        };
        for crew in &mut self.crew {
            if crew.health > 0.0
                && crew.station_id == Some(station_id)
                && crew.room_id == room_id
                && working_now(crew.station_id, crew.watch_offset_min, minute)
                && crew.activity != Activity::Eating
                && crew.activity != Activity::Treating
            {
                crew.activity = activity;
            }
        }
    }

    fn finish_recipe(&mut self, room_id: u32, recipe_id: RecipeId) {
        let deposit = if recipe_id == RecipeId::CookMeal {
            self.first_room(RoomKind::Mess).unwrap_or(room_id)
        } else {
            room_id
        };
        for (good, qty) in self.scaled_recipe_pairs(recipe_id, recipe(recipe_id).outputs) {
            self.add_stock(deposit, good, qty);
        }
        if workshop_wears_tools(recipe_id) {
            let worn = self.take_up_to(Good::ToolKg, TOOL_WEAR_KG);
            if worn > 0.0 {
                if let Some(scrap_room) = self.first_room(RoomKind::MetalStore) {
                    self.add_stock(scrap_room, Good::ScrapKg, worn);
                }
            }
        }
    }

    fn food_plant_scale(&self) -> f64 {
        food_plant_scale(self.unscaled_renewable_kg_per_day())
    }

    /// Published hydroponic and fishing yield, counting only watches outside Florida night.
    fn unscaled_renewable_kg_per_day(&self) -> f64 {
        let hydro: f64 = self
            .crops
            .iter()
            .map(|crop| {
                let staffed = f64::from(self.room_duty_minutes(crop.room_id));
                crop.area_m2 * HYDRO_YIELD_KG_PER_M2 / HYDRO_CYCLE_DAYS * (staffed / 1440.0)
            })
            .sum();
        let fish: f64 = self
            .crew
            .iter()
            .filter(|crew| crew.department == Department::Fishing && crew.station_id.is_some())
            .map(|crew| {
                FISH_KG_PER_FISHER_DAY
                    * f64::from(watch_duty_minutes(self.planned_watch_offset(crew)))
                    / 1440.0
            })
            .sum();
        hydro + fish
    }

    /// Muster watch for a named crew hand. Passengers have no station.
    fn planned_watch_offset(&self, crew: &CrewMember) -> u32 {
        let index = self
            .crew
            .iter()
            .filter(|other| {
                other.department == crew.department
                    && other.id < crew.id
                    && (other.id as usize) < CREW_COUNT
            })
            .count() as u32;
        (index % 3) * 480
    }

    fn room_duty_minutes(&self, room_id: u32) -> u32 {
        let offsets: Vec<u32> = self
            .crew
            .iter()
            .filter(|crew| {
                crew.station_id.is_some_and(|station_id| {
                    self.stations
                        .get(station_id as usize)
                        .is_some_and(|station| station.room_id == room_id)
                })
            })
            .map(|crew| self.planned_watch_offset(crew))
            .collect();
        (0..1440)
            .filter(|&minute| {
                offsets
                    .iter()
                    .any(|&offset| working_now(Some(0), offset, minute))
            })
            .count() as u32
    }

    fn recipe_scale(&self, recipe_id: RecipeId) -> f64 {
        match recipe_id {
            RecipeId::Desalinate => water_plant_scale(),
            RecipeId::BakeBread | RecipeId::CookMeal | RecipeId::CompostNutrients => {
                self.food_plant_scale()
            }
            RecipeId::SpinCloth
            | RecipeId::SewGarment
            | RecipeId::SawPlanks
            | RecipeId::RepairTools
            | RecipeId::RecycleMetal
            | RecipeId::ForgeFitting
            | RecipeId::WashClothes => 1.0,
        }
    }

    fn scaled_recipe_pairs(&self, recipe_id: RecipeId, pairs: &[(Good, f64)]) -> Vec<(Good, f64)> {
        let scale = self.recipe_scale(recipe_id);
        pairs
            .iter()
            .map(|(good, qty)| (*good, qty * scale))
            .collect()
    }

    fn tick_hydro(&mut self, minute: u32, fraction: f64) {
        let crop_count = self.crops.len();
        for index in 0..crop_count {
            let room_id = self.crops[index].room_id;
            let staff = if self.room_staffed(room_id, minute) {
                1.0
            } else {
                0.0
            };
            let area_m2 = self.crops[index].area_m2;
            let water = irrigation_l(area_m2) * staff * fraction;
            let irrigated = water <= 0.0 || self.take_good(Good::WaterL, water);
            if water > 0.0 && !irrigated {
                self.add_crop_stress(room_id, 1.0 / 1440.0);
                if self.crop_stress_days(room_id) > CROP_STRESS_DAYS {
                    self.crops[index].progress_days =
                        (self.crops[index].progress_days - 1.0 / 1440.0).max(0.0);
                }
                continue;
            }
            if irrigated && staff > 0.0 && fraction > 0.0 {
                self.add_crop_stress(room_id, -1.0 / 1440.0);
            }
            self.crops[index].progress_days += (1.0 / 1440.0) * fraction * staff;
            if self.crops[index].progress_days + 1e-12 < HYDRO_CYCLE_DAYS {
                continue;
            }
            let area = self.crops[index].area_m2;
            let scale = self.food_plant_scale();
            let nutrients = area * HYDRO_NUTRIENT_PER_M2 * scale;
            if !self.take_good(Good::NutrientKg, nutrients) {
                self.crops[index].progress_days = HYDRO_CYCLE_DAYS;
                continue;
            }
            let yield_factor = harvest_yield_factor(self.crop_stress_days(room_id));
            let vegetables = area * HYDRO_YIELD_KG_PER_M2 * scale * yield_factor;
            let store = self.first_room(RoomKind::ColdStore).unwrap_or(room_id);
            self.add_stock(store, Good::VegetablesKg, vegetables);
            self.add_stock(room_id, Good::CompostKg, vegetables * 0.25);
            self.crops[index].progress_days = 0.0;
            self.set_crop_stress(room_id, 0.0);
        }
    }

    fn tick_fishing(&mut self, minute: u32) {
        let mut present = 0.0;
        for crew in &self.crew {
            let Some(station_id) = crew.station_id else {
                continue;
            };
            let Some(station) = self.stations.get(station_id as usize) else {
                continue;
            };
            let Some(room) = self.rooms.get(station.room_id as usize) else {
                continue;
            };
            if is_alive(crew)
                && room.kind == RoomKind::Fishing
                && crew.room_id == room.id
                && crew.health > 0.0
                && working_now(crew.station_id, crew.watch_offset_min, minute)
            {
                present += (if crew.fatigue >= 1.0 { 0.5 } else { 1.0 })
                    * heat_factor(self.support.cabin_temp_c);
            }
        }
        if present <= 0.0 {
            return;
        }
        let kg = present * FISH_KG_PER_FISHER_DAY * self.food_plant_scale() / 1440.0;
        if let Some(room_id) = self.first_room(RoomKind::ColdStore) {
            self.add_stock(room_id, Good::FishKg, kg);
        }
    }

    fn tick_wear(&mut self, minute: u32) {
        if minute != 0 {
            return;
        }
        self.boil_off_lng();
        self.spoil_perishables();
        let worn = self.total(Good::GarmentKg) * 0.002;
        if worn <= 0.0 {
            return;
        }
        if self.take_good(Good::GarmentKg, worn) {
            if let Some(room_id) = self.first_room(RoomKind::Sewing) {
                self.add_stock(room_id, Good::ScrapKg, worn);
            }
        }
    }

    fn tick_economy(&mut self, minute: u32) {
        self.hydrate_economy();
        if minute == 0 {
            self.settle_hotel_day();
        }
        if is_tender_arrival(self.last_tick_unix) {
            self.receive_tender();
        }
        if self.food_days() < 3.0 && minute == 0 {
            self.log_ship(
                LifeEvent::StoresLow,
                &format!(
                    "food stores hold {:.2} days; the next tender is the weekly provisioning",
                    self.food_days()
                ),
            );
        }
    }

    fn settle_hotel_day(&mut self) {
        let day = florida_civil_day(self.last_tick_unix);
        if self.economy.last_payroll_day == day {
            return;
        }
        let living_crew = self
            .crew
            .iter()
            .filter(|crew| (crew.id as usize) < CREW_COUNT && is_alive(crew))
            .count();
        let living_passengers = self
            .crew
            .iter()
            .filter(|crew| (crew.id as usize) >= CREW_COUNT && is_alive(crew))
            .count();
        let quality = hotel_quality_process(
            hotel_quality(
                self.food_days(),
                self.water_days(),
                self.support.emergency_online,
            ),
            self.total(Good::WastewaterL),
            self.support.cabin_temp_c,
        );
        let revenue = daily_revenue_usd(living_passengers, quality);
        let wages = daily_wages_usd(living_crew);
        self.economy.cash_usd += revenue - wages;
        self.economy.last_payroll_day = day;
        self.log_ship(
            LifeEvent::HotelSettled,
            &format!(
                "hotel day settled; revenue {revenue:.2} wages {wages:.2} cash {:.2} quality {quality:.3}",
                self.economy.cash_usd
            ),
        );
    }

    fn receive_tender(&mut self) {
        let week = florida_week_monday(self.last_tick_unix);
        if self.economy.last_tender_week == week {
            return;
        }
        let mut order = weekly_tender_order();
        if let Some(lng) = order.iter_mut().find(|line| line.good == Good::LngKg) {
            lng.qty = lng.qty.min(lng_room_kg(self.total(Good::LngKg)));
        }
        self.hydrate_island();
        for line in &mut order {
            line.qty = line.qty.min(self.island.stock(line.good));
        }
        let invoice = tender_invoice_usd(&order);
        let paid = if invoice <= 1e-9 {
            1.0
        } else if self.economy.cash_usd <= 0.0 {
            0.0
        } else {
            (self.economy.cash_usd / invoice).clamp(0.0, 1.0)
        };
        let spend = invoice * paid;
        self.economy.cash_usd -= spend;
        let mut food_kg = 0.0;
        for line in order {
            let qty = self.island.take_for_tender(line.good, line.qty * paid);
            if qty <= 0.0 {
                continue;
            }
            self.deposit(tender_room(line.good), line.good, qty);
            if matches!(
                line.good,
                Good::VegetablesKg | Good::FishKg | Good::FlourKg | Good::BreadKg
            ) {
                food_kg += qty;
            }
        }
        self.economy.last_tender_week = week;
        self.log_ship(
            LifeEvent::TenderArrived,
            &format!(
                "weekly tender delivered {food_kg:.1} kg of food at paid fraction {paid:.3}; cash {:.2}",
                self.economy.cash_usd
            ),
        );
    }

    fn food_days(&self) -> f64 {
        let edible = self.total(Good::MealKg)
            + self.total(Good::BreadKg)
            + self.total(Good::VegetablesKg)
            + self.total(Good::FishKg);
        edible / (self.crew.len().max(1) as f64 * crate::support::FOOD_KG_PER_PERSON_DAY)
    }

    fn water_days(&self) -> f64 {
        self.total(Good::WaterL)
            / (self.crew.len().max(1) as f64 * crate::support::water_l_per_person_day())
    }

    fn tick_movement(&mut self, minute: u32) {
        let living = self.living_by_room();
        let social = self.social_rooms();
        let rooms = self.rooms.len();
        let doors = self.doors.clone();
        with_path_cache(rooms, &doors, |adj, hops| {
            let goals: Vec<u32> = self
                .crew
                .iter()
                .map(|crew| self.goal_room(crew, minute, adj, hops, &living, &social))
                .collect();
            let mut movers = MoveCache::new(self);
            for (index, goal) in goals.into_iter().enumerate() {
                if !is_alive(&self.crew[index]) {
                    continue;
                }
                self.move_crew(index, goal, minute, adj, hops, &mut movers);
            }
        });
    }

    fn goal_room(
        &self,
        crew: &CrewMember,
        minute: u32,
        adj: &[Vec<u32>],
        hops: &mut HopCache,
        living: &[u32],
        social: &[u32],
    ) -> u32 {
        let distances = hops.distances(adj, crew.room_id);
        if crew.health < 0.55 {
            if let Some(room_id) = self.nearest_treatment_from(distances) {
                return room_id;
            }
        }
        if crew.thirst > 0.7 {
            if let Some(room_id) = self.nearest_room_from(distances, RoomKind::WaterStore) {
                return room_id;
            }
        }
        if crew.hunger > 0.7 {
            if let Some(room_id) = self.nearest_dining_from(distances) {
                return room_id;
            }
            if let Some(room_id) = self.nearest_room_from(distances, RoomKind::Mess) {
                return room_id;
            }
        }
        if is_night_minute(minute) && crew.department != Department::Clinic {
            return crew.berth_id;
        }
        if on_duty(crew, minute) {
            if let Some(station_id) = crew.station_id {
                if let Some(station) = self.stations.get(station_id as usize) {
                    return station.room_id;
                }
            }
        }
        if is_night_minute(minute) {
            return crew.berth_id;
        }
        if crew.fatigue > 0.6 {
            let in_head = self
                .rooms
                .get(crew.room_id as usize)
                .is_some_and(|room| room.kind == RoomKind::Head);
            if in_head {
                return crew.berth_id;
            }
            if let Some(room_id) = self.first_room(RoomKind::Head) {
                return room_id;
            }
        } else if !working_now(crew.station_id, crew.watch_offset_min, minute)
            && crew.hunger <= 0.6
            && crew.companionship > 0.6
        {
            if let Some(room_id) = self.company_room(crew, living, social) {
                return room_id;
            }
        }
        self.social_room_for(crew.id, social)
            .unwrap_or(crew.berth_id)
    }

    fn social_rooms(&self) -> Vec<u32> {
        self.rooms
            .iter()
            .filter(|room| matches!(room.kind, RoomKind::Mess | RoomKind::Restaurant))
            .map(|room| room.id)
            .collect()
    }

    fn social_room_for(&self, crew_id: u32, social: &[u32]) -> Option<u32> {
        if social.is_empty() {
            None
        } else {
            Some(social[crew_id as usize % social.len()])
        }
    }

    fn company_room(&self, crew: &CrewMember, living: &[u32], social: &[u32]) -> Option<u32> {
        let mut occupied = Vec::new();
        let mut empty = None;
        for &room_id in social {
            let count = living.get(room_id as usize).copied().unwrap_or(0);
            let others = if crew.health > 0.0 && crew.room_id == room_id {
                count.saturating_sub(1)
            } else {
                count
            };
            if others >= 1 {
                occupied.push(room_id);
            } else if empty.is_none() {
                empty = Some(room_id);
            }
        }
        if occupied.is_empty() {
            empty
        } else {
            Some(occupied[crew.id as usize % occupied.len()])
        }
    }

    fn living_by_room(&self) -> Vec<u32> {
        let mut counts = vec![0; self.rooms.len()];
        for crew in &self.crew {
            let index = crew.room_id as usize;
            if crew.health > 0.0 && index < counts.len() {
                counts[index] += 1;
            }
        }
        counts
    }

    fn move_crew(
        &mut self,
        index: usize,
        goal: u32,
        minute: u32,
        adj: &[Vec<u32>],
        hops: &mut HopCache,
        movers: &mut MoveCache,
    ) {
        let current = self.crew[index].room_id;
        if current == goal {
            if self.strolls_in_place(index, minute) {
                self.stroll_in_room(index, minute, movers);
            } else {
                self.spread_in_room(index, movers);
            }
            return;
        }
        let budget = walk_step_metres(self.crew[index].health, self.crew[index].fatigue)
            * heat_factor(self.support.cabin_temp_c) as f32;
        if budget <= f32::EPSILON {
            return;
        }
        let Some(next) = next_hop_cached(adj, current, goal, hops) else {
            return;
        };
        let (target_deck, target_id, tx, ty, doorway) = {
            let Some(target) = self.rooms.get(next as usize) else {
                return;
            };
            let Some(from_room) = self.rooms.get(current as usize) else {
                return;
            };
            let (tx, ty) = if next == goal {
                self.stand_target(index, next, movers)
            } else {
                polygon_centroid(&target.polygon)
            };
            let doorway = if from_room.deck == target.deck {
                shared_edge_span(&from_room.polygon, &target.polygon).map(EdgeSpan::midpoint)
            } else {
                None
            };
            (target.deck, target.id, tx, ty, doorway)
        };
        let mut x = self.crew[index].x;
        let mut y = self.crew[index].y;
        let entered = walk_through_door(&mut x, &mut y, doorway, tx, ty, budget);
        if entered {
            self.crew[index].room_id = target_id;
            self.crew[index].deck = target_deck;
        }
        self.crew[index].x = x;
        self.crew[index].y = y;
        if self.crew[index].activity != Activity::Eating
            && self.crew[index].activity != Activity::Treating
        {
            self.crew[index].activity = Activity::Walking;
        }
        movers.relocate(
            index,
            current,
            self.crew[index].room_id,
            self.crew[index].x,
            self.crew[index].y,
        );
        if self.crew[index].room_id == goal {
            self.spread_in_room(index, movers);
        }
    }

    /// Point this person should occupy in `room_id`, ignoring their current coordinates.
    fn stand_target(&self, index: usize, room_id: u32, movers: &mut MoveCache) -> (f32, f32) {
        let Some(polygon) = self.rooms.get(room_id as usize).map(|room| &room.polygon) else {
            return (self.crew[index].x, self.crew[index].y);
        };
        let spots = movers.spots(self, room_id).points.clone();
        movers
            .first_free_spot(room_id, index, &spots)
            .unwrap_or_else(|| polygon_centroid(polygon))
    }

    /// Off-duty people already in a daytime mess or restaurant keep walking.
    fn strolls_in_place(&self, index: usize, minute: u32) -> bool {
        if is_night_minute(minute) {
            return false;
        }
        let Some(crew) = self.crew.get(index) else {
            return false;
        };
        if on_duty(crew, minute)
            || crew.activity == Activity::Eating
            || crew.activity == Activity::Treating
        {
            return false;
        }
        self.rooms
            .get(crew.room_id as usize)
            .is_some_and(|room| matches!(room.kind, RoomKind::Mess | RoomKind::Restaurant))
    }

    /// Walk toward another stand spot in the current room.
    fn stroll_in_room(&mut self, index: usize, minute: u32, movers: &mut MoveCache) {
        let budget = walk_step_metres(self.crew[index].health, self.crew[index].fatigue)
            * heat_factor(self.support.cabin_temp_c) as f32;
        if budget <= f32::EPSILON {
            return;
        }
        let room_id = self.crew[index].room_id;
        let spots = movers.spots(self, room_id).points.clone();
        let current = (self.crew[index].x, self.crew[index].y);
        let Some((tx, ty)) =
            next_stroll_spot(&spots, current, self.crew[index].id, minute, |spot| {
                movers.taken_by_other(room_id, index, spot)
            })
        else {
            self.spread_in_room(index, movers);
            return;
        };
        let mut x = current.0;
        let mut y = current.1;
        let _ = walk_toward(&mut x, &mut y, tx, ty, budget);
        self.crew[index].x = x;
        self.crew[index].y = y;
        if self.crew[index].activity != Activity::Eating
            && self.crew[index].activity != Activity::Treating
        {
            self.crew[index].activity = Activity::Walking;
        }
        movers.relocate(index, room_id, room_id, x, y);
        if movers
            .living_other_at(self, room_id, index, (x, y))
            .is_some()
            && self.swap_stroll_origin(index, room_id, current, (x, y), &spots, movers)
        {
            return;
        }
        if movers.taken_by_other(room_id, index, (x, y))
            && movers
                .living_other_at(self, room_id, index, (x, y))
                .is_none()
        {
            return;
        }
        self.spread_in_room(index, movers);
    }

    /// In a full room the only free stand spot is the one just left. Move every
    /// living diner off the destination so the walker is not left sharing it
    /// and the stroll is not undone. Dead crew stay where they died.
    fn swap_stroll_origin(
        &mut self,
        index: usize,
        room_id: u32,
        origin: (f32, f32),
        dest: (f32, f32),
        spots: &[(f32, f32)],
        movers: &mut MoveCache,
    ) -> bool {
        if same_point(origin, dest) || !spots.iter().any(|spot| same_point(*spot, origin)) {
            return false;
        }
        let mut moved = false;
        while let Some(other) = movers.living_other_at(self, room_id, index, dest) {
            let point = if !movers.taken_by_other(room_id, index, origin) {
                origin
            } else {
                match movers.first_free_spot(room_id, index, spots) {
                    Some(free) if !same_point(free, dest) => free,
                    _ => origin,
                }
            };
            self.crew[other].x = point.0;
            self.crew[other].y = point.1;
            movers.relocate(other, room_id, room_id, point.0, point.1);
            moved = true;
        }
        moved && movers.living_other_at(self, room_id, index, dest).is_none()
    }

    /// Give a living person their own point when they are already in the goal room.
    fn spread_in_room(&mut self, index: usize, movers: &mut MoveCache) {
        if self.crew.get(index).is_none_or(|crew| crew.health <= 0.0) {
            return;
        }
        let room_id = self.crew[index].room_id;
        let current = (self.crew[index].x, self.crew[index].y);
        let Some(polygon) = self
            .rooms
            .get(room_id as usize)
            .map(|room| room.polygon.as_slice())
        else {
            return;
        };
        let spots = movers.spots(self, room_id).clone();
        if movers.keeps_current(room_id, index, &spots, polygon, current) {
            return;
        }
        let Some(point) = movers.first_free_spot(room_id, index, &spots.points) else {
            return;
        };
        self.crew[index].x = point.0;
        self.crew[index].y = point.1;
        movers.relocate(index, room_id, room_id, point.0, point.1);
    }

    fn station_staffed(&self, station_id: u32, minute: u32) -> bool {
        let Some(station) = self.stations.get(station_id as usize) else {
            return false;
        };
        self.crew.iter().any(|crew| {
            is_alive(crew)
                && crew.station_id == Some(station_id)
                && crew.room_id == station.room_id
                && working_now(crew.station_id, crew.watch_offset_min, minute)
        })
    }

    fn room_staffed(&self, room_id: u32, minute: u32) -> bool {
        self.crew.iter().any(|crew| {
            is_alive(crew)
                && crew.room_id == room_id
                && crew.station_id.is_some_and(|station_id| {
                    self.stations
                        .get(station_id as usize)
                        .is_some_and(|station| station.room_id == room_id)
                })
                && working_now(crew.station_id, crew.watch_offset_min, minute)
        })
    }

    fn take_bite(&mut self, room_id: u32, cold_stores: &[u32]) -> Option<(f64, f64, &'static str)> {
        let here = [room_id];
        if self.take_from_rooms(&here, Good::MealKg, MEAL_PORTION_KG) {
            return Some((MEAL_PORTION_KG, HUNGER_RELIEF, "meals"));
        }
        if self.take_from_rooms(&here, Good::BreadKg, BREAD_BITE_KG) {
            return Some((BREAD_BITE_KG, FALLBACK_HUNGER_RELIEF, "bread"));
        }
        if self.take_from_rooms(&here, Good::FishKg, STORED_BITE_KG)
            || self.take_from_rooms(cold_stores, Good::FishKg, STORED_BITE_KG)
        {
            return Some((STORED_BITE_KG, FALLBACK_HUNGER_RELIEF, "fish"));
        }
        if self.take_from_rooms(&here, Good::VegetablesKg, STORED_BITE_KG)
            || self.take_from_rooms(cold_stores, Good::VegetablesKg, STORED_BITE_KG)
        {
            return Some((STORED_BITE_KG, FALLBACK_HUNGER_RELIEF, "vegetables"));
        }
        None
    }

    fn log_bite(&mut self, index: usize, qty: f64, relief: f64, food: &str) {
        let hunger_before = self.crew[index].hunger;
        self.crew[index].hunger = (hunger_before - relief).max(0.0);
        self.crew[index].activity = Activity::Eating;
        let hunger_after = self.crew[index].hunger;
        self.log_life(
            index,
            LifeEvent::Ate,
            &format!("ate {qty:.2} kg of {food}; hunger {hunger_before:.3} -> {hunger_after:.3}"),
        );
        if hunger_before > 0.85 && hunger_after <= 0.85 {
            self.log_life(
                index,
                LifeEvent::HungerEased,
                "hunger fell to 0.85 or below after eating",
            );
        }
    }

    fn tick_processes(&mut self, minute: u32) {
        self.hydrate_processes();
        let people = self.crew.len().max(1);
        let edible = self.total(Good::MealKg)
            + self.total(Good::BreadKg)
            + self.total(Good::VegetablesKg)
            + self.total(Good::FishKg);
        self.support.scarcity_index = scarcity_index(
            crate::processes::food_days(edible, people),
            crate::processes::water_days(self.total(Good::WaterL), people),
            lng_days(self.total(Good::LngKg), people),
        );
        if minute != 0 {
            return;
        }
        let day = florida_civil_day(self.last_tick_unix);
        if self.support.last_process_day == day {
            return;
        }
        self.support.labor_hours_yesterday = self.support.labor_minutes_today / 60.0;
        self.support.labor_minutes_today = 0.0;
        self.support.lng_burned_yesterday_kg = self.support.lng_burned_today_kg;
        self.support.lng_burn_unposted_kg += self.support.lng_burned_today_kg;
        self.support.lng_burned_today_kg = 0.0;
        self.support.last_process_day = day;
    }

    /// Clear closed-day LNG burn after the Midgard energy journal posts it.
    pub fn clear_posted_lng_burn(&mut self) {
        self.support.lng_burn_unposted_kg = 0.0;
    }

    fn tick_illness(&mut self) {
        let wastewater = self.total(Good::WastewaterL);
        if !sanitary_casualty(wastewater, self.support.cabin_temp_c) {
            return;
        }
        let minute = (self.last_tick_unix / STEP_SECONDS).unsigned_abs();
        let seed = self.seed;
        for crew in &mut self.crew {
            if crew.health <= 0.0 {
                continue;
            }
            if illness_due(seed, minute, crew.id) {
                crew.health = (crew.health - 0.01).max(0.0);
            }
        }
    }

    fn staffed_labor_minutes(&self, minute: u32) -> f64 {
        self.crew
            .iter()
            .filter(|crew| {
                is_alive(crew)
                    && (crew.id as usize) < CREW_COUNT
                    && working_now(crew.station_id, crew.watch_offset_min, minute)
                    && crew.station_id.is_some_and(|station_id| {
                        self.stations
                            .get(station_id as usize)
                            .is_some_and(|station| station.room_id == crew.room_id)
                    })
            })
            .count() as f64
    }

    fn take_engine_repair_parts(&mut self) -> bool {
        let tools = ENGINE_REPAIR_TOOLS_KG / f64::from(ENGINE_REPAIR_MINUTES);
        let metal = ENGINE_REPAIR_METAL_KG / f64::from(ENGINE_REPAIR_MINUTES);
        if self.total(Good::ToolKg) + 1e-9 < tools || self.total(Good::MetalKg) + 1e-9 < metal {
            return false;
        }
        let took_tools = self.take_up_to(Good::ToolKg, tools);
        let took_metal = self.take_up_to(Good::MetalKg, metal);
        if took_tools > 0.0 {
            if let Some(room_id) = self.first_room(RoomKind::MetalStore) {
                self.add_stock(room_id, Good::ScrapKg, took_tools);
            }
        }
        took_tools + 1e-9 >= tools && took_metal + 1e-9 >= metal
    }

    fn boil_off_lng(&mut self) {
        let lost = self.total(Good::LngKg) * LNG_BOILOFF_PER_DAY;
        if lost > 0.0 {
            let _ = self.take_up_to(Good::LngKg, lost);
        }
    }

    fn crop_stress_days(&self, room_id: u32) -> f64 {
        self.support
            .crop_stress
            .iter()
            .find(|crop| crop.room_id == room_id)
            .map(|crop| crop.stress_days)
            .unwrap_or(0.0)
    }

    fn add_crop_stress(&mut self, room_id: u32, delta: f64) {
        if let Some(crop) = self
            .support
            .crop_stress
            .iter_mut()
            .find(|crop| crop.room_id == room_id)
        {
            crop.stress_days = (crop.stress_days + delta).max(0.0);
            return;
        }
        self.support.crop_stress.push(CropStress {
            room_id,
            stress_days: delta.max(0.0),
        });
    }

    fn set_crop_stress(&mut self, room_id: u32, stress_days: f64) {
        if let Some(crop) = self
            .support
            .crop_stress
            .iter_mut()
            .find(|crop| crop.room_id == room_id)
        {
            crop.stress_days = stress_days.max(0.0);
        }
    }

    fn medic_on_duty(&self, room_id: u32, minute: u32) -> bool {
        self.crew.iter().any(|crew| {
            crew.room_id == room_id
                && crew.health > 0.0
                && crew.skill == Skill::Medicine
                && on_duty(crew, minute)
        })
    }

    fn spoil_perishables(&mut self) {
        let cold_stores = self.rooms_of(RoomKind::ColdStore);
        let refrigerated = fraction(self.power.hotel_served, self.power.hotel_demanded) >= 0.999;
        let mut compost = 0.0;
        for stock in &mut self.stocks {
            let fraction_lost = spoil_fraction(stock.good);
            if fraction_lost <= 0.0 || (refrigerated && cold_stores.contains(&stock.room_id)) {
                continue;
            }
            let lost = stock.qty * fraction_lost;
            stock.qty -= lost;
            compost += lost;
        }
        if compost > 0.0 {
            if let Some(room_id) = self.first_room(RoomKind::WasteTreatment) {
                self.add_stock(room_id, Good::CompostKg, compost);
            }
        }
    }

    fn dining_rooms(&self) -> Vec<u32> {
        self.rooms
            .iter()
            .filter(|room| {
                matches!(
                    room.kind,
                    RoomKind::Mess | RoomKind::Restaurant | RoomKind::Galley
                )
            })
            .map(|room| room.id)
            .collect()
    }

    fn room_qty(&self, room_id: u32, good: Good) -> f64 {
        self.stocks
            .iter()
            .filter(|stock| stock.room_id == room_id && stock.good == good)
            .map(|stock| stock.qty)
            .sum()
    }

    fn dining_with_meal(&self) -> Option<u32> {
        self.dining_rooms()
            .into_iter()
            .find(|&room_id| self.room_qty(room_id, Good::MealKg) + 1e-9 >= MEAL_PORTION_KG)
    }

    /// Nearest mess, restaurant, or galley that holds a meal. A tie keeps the lower room id.
    fn nearest_dining_from(&self, distances: &[u16]) -> Option<u32> {
        let mut best: Option<(u32, u32)> = None;
        for room_id in self.dining_rooms() {
            if self.room_qty(room_id, Good::MealKg) + 1e-9 < MEAL_PORTION_KG {
                continue;
            }
            let Some(distance) = hop_of(distances, room_id) else {
                continue;
            };
            let closer = best.is_none_or(|(best_distance, best_id)| {
                distance < best_distance || (distance == best_distance && room_id < best_id)
            });
            if closer {
                best = Some((distance, room_id));
            }
        }
        best.map(|(_, id)| id).or_else(|| self.dining_with_meal())
    }

    #[cfg(test)]
    fn mess_or_restaurant(&self) -> Option<u32> {
        self.rooms
            .iter()
            .find(|room| matches!(room.kind, RoomKind::Mess | RoomKind::Restaurant))
            .map(|room| room.id)
    }

    fn rooms_of(&self, kind: RoomKind) -> Vec<u32> {
        self.rooms
            .iter()
            .filter(|room| room.kind == kind)
            .map(|room| room.id)
            .collect()
    }

    fn log_life(&self, index: usize, event: LifeEvent, detail: &str) {
        let listening = if event.warns() {
            tracing::enabled!(target: "timehelm::life", tracing::Level::WARN)
        } else {
            tracing::enabled!(target: "timehelm::life", tracing::Level::INFO)
        };
        if !listening {
            return;
        }
        let meals_kg = self.total(Good::MealKg);
        let water_l = self.total(Good::WaterL);
        let medical_kg = self.total(Good::MedicalKg);
        let sim_unix = self.last_tick_unix;
        let sim_utc = format_unix_utc(sim_unix);
        let Some((crew_id, name, room_id, deck, hunger, thirst, fatigue, health, activity)) =
            self.crew.get(index).map(|crew| {
                (
                    crew.id,
                    crew.name.clone(),
                    crew.room_id,
                    crew.deck,
                    crew.hunger,
                    crew.thirst,
                    crew.fatigue,
                    crew.health,
                    crew.activity.label(),
                )
            })
        else {
            return;
        };
        let room = match self.rooms.get(room_id as usize) {
            Some(room) => format!("{} ({})", room.name, room.kind.label()),
            None => format!("room {room_id}"),
        };
        let token = event.token();
        let line = format!(
            "{token}: {detail}; crew_id={crew_id} name=\"{name}\" sim_unix={sim_unix} sim_utc=\"{sim_utc}\" room_id={room_id} room=\"{room}\" deck={deck} hunger={hunger:.4} thirst={thirst:.4} fatigue={fatigue:.4} health={health:.4} activity=\"{activity}\" meals_kg={meals_kg:.4} water_l={water_l:.4} medical_kg={medical_kg:.4}"
        );
        emit_life(event, &line);
    }

    fn log_ship(&self, event: LifeEvent, detail: &str) {
        let token = event.token();
        let sim_unix = self.last_tick_unix;
        let sim_utc = format_unix_utc(sim_unix);
        let meals_kg = self.total(Good::MealKg);
        let water_l = self.total(Good::WaterL);
        let medical_kg = self.total(Good::MedicalKg);
        let line = format!(
            "{token}: {detail}; sim_unix={sim_unix} sim_utc=\"{sim_utc}\" meals_kg={meals_kg:.4} water_l={water_l:.4} medical_kg={medical_kg:.4}"
        );
        emit_life(event, &line);
    }
}

/// Need and life transitions from one minute of [`World::step`].
///
/// Logging does not change the step. Health reaching 0 leaves the person aboard.
#[derive(Clone, Copy)]
enum LifeEvent {
    Ate,
    Drank,
    Starving,
    Dehydrated,
    HungerEased,
    ThirstEased,
    Critical,
    Died,
    Treated,
    Asleep,
    Awoke,
    MealsExhausted,
    WaterExhausted,
    MedicalExhausted,
    TenderArrived,
    HotelSettled,
    StoresLow,
}

impl LifeEvent {
    fn token(self) -> &'static str {
        match self {
            LifeEvent::Ate => "ate",
            LifeEvent::Drank => "drank",
            LifeEvent::Starving => "starving",
            LifeEvent::Dehydrated => "dehydrated",
            LifeEvent::HungerEased => "hunger_eased",
            LifeEvent::ThirstEased => "thirst_eased",
            LifeEvent::Critical => "critical",
            LifeEvent::Died => "died",
            LifeEvent::Treated => "treated",
            LifeEvent::Asleep => "asleep",
            LifeEvent::Awoke => "awoke",
            LifeEvent::MealsExhausted => "meals_exhausted",
            LifeEvent::WaterExhausted => "water_exhausted",
            LifeEvent::MedicalExhausted => "medical_exhausted",
            LifeEvent::TenderArrived => "tender_arrived",
            LifeEvent::HotelSettled => "hotel_settled",
            LifeEvent::StoresLow => "stores_low",
        }
    }

    fn warns(self) -> bool {
        matches!(
            self,
            LifeEvent::Starving
                | LifeEvent::Dehydrated
                | LifeEvent::Critical
                | LifeEvent::Died
                | LifeEvent::MealsExhausted
                | LifeEvent::WaterExhausted
                | LifeEvent::MedicalExhausted
                | LifeEvent::StoresLow
        )
    }
}

fn tender_room(good: Good) -> RoomKind {
    match good {
        Good::VegetablesKg | Good::FishKg => RoomKind::ColdStore,
        Good::FlourKg | Good::SaltKg | Good::YeastKg | Good::FibreKg => RoomKind::DryStore,
        Good::MedicalKg => RoomKind::Clinic,
        Good::LngKg => RoomKind::FuelStore,
        Good::TimberKg | Good::PlankKg => RoomKind::TimberStore,
        Good::MetalKg | Good::ScrapKg | Good::IronKg | Good::CopperKg | Good::RareEarthKg => {
            RoomKind::MetalStore
        }
        Good::WaterL
        | Good::BreadKg
        | Good::MealKg
        | Good::ClothKg
        | Good::GarmentKg
        | Good::ToolKg
        | Good::NutrientKg
        | Good::CompostKg
        | Good::GraniteKg
        | Good::SeawaterL
        | Good::BrineL
        | Good::WaterVaporKg
        | Good::WastewaterL
        | Good::ProcessLossKg => RoomKind::DryStore,
    }
}

fn harm_cause(hunger: f64, thirst: f64) -> Option<(&'static str, &'static str)> {
    match (hunger > 0.85, thirst > 0.85) {
        (true, false) => Some(("hunger", "hunger")),
        (false, true) => Some(("thirst", "thirst")),
        (true, true) => Some(("hunger and thirst", "hunger_and_thirst")),
        (false, false) => None,
    }
}

fn emit_life(event: LifeEvent, line: &str) {
    if event.warns() {
        tracing::warn!(target: "timehelm::life", "{line}");
    } else {
        tracing::info!(target: "timehelm::life", "{line}");
    }
}

enum DemandTag {
    ClinicBase,
    Hvac,
    Hotel,
    Hydro,
    Station(usize),
}

fn fraction(served: f64, demanded: f64) -> f64 {
    if demanded <= 1e-12 {
        1.0
    } else {
        (served / demanded).clamp(0.0, 1.0)
    }
}

/// Keep reported kilowatt-hours stable across a JSON persist.
fn json_kwh(value: f64) -> f64 {
    if value == 0.0 {
        0.0
    } else {
        (value * 1_000_000.0).round() / 1_000_000.0
    }
}

fn class_sum(demands: &[(PowerClass, f64)], class: PowerClass) -> f64 {
    demands
        .iter()
        .filter(|(kind, _)| *kind == class)
        .map(|(_, kwh)| *kwh)
        .sum()
}

fn class_served(demands: &[(PowerClass, f64)], served: &[f64], class: PowerClass) -> f64 {
    demands
        .iter()
        .enumerate()
        .filter(|(_, (kind, _))| *kind == class)
        .map(|(index, _)| served[index])
        .sum()
}

fn minute_of_day(unix: i64) -> u32 {
    florida_minute_of_day(unix)
}

fn is_alive(crew: &CrewMember) -> bool {
    crew.health > 0.0
}

pub fn on_shift(offset_min: u32, minute_of_day: u32) -> bool {
    let local = (minute_of_day + offset_min) % 1440;
    local < 8 * 60
}

/// On duty only with a station, outside Florida night, and inside the 8-hour watch.
fn working_now(station_id: Option<u32>, offset_min: u32, minute_of_day: u32) -> bool {
    station_id.is_some() && !is_night_minute(minute_of_day) && on_shift(offset_min, minute_of_day)
}

/// Clinic watches keep the hospital open through Florida night.
fn on_duty(crew: &CrewMember, minute_of_day: u32) -> bool {
    if crew.department == Department::Clinic {
        crew.station_id.is_some()
            && crew.health > 0.0
            && on_shift(crew.watch_offset_min, minute_of_day)
    } else {
        working_now(crew.station_id, crew.watch_offset_min, minute_of_day)
    }
}

fn point_key(point: (f32, f32)) -> (i32, i32) {
    (
        (point.0 / POINT_SHARE_M).round() as i32,
        (point.1 / POINT_SHARE_M).round() as i32,
    )
}

struct MoveCache {
    by_room: Vec<Vec<usize>>,
    points: Vec<(f32, f32)>,
    spots: Vec<Option<StandSpots>>,
    occupied: Vec<HashMap<(i32, i32), Vec<usize>>>,
    /// True after a scan found no free stand spot in that room.
    filled: Vec<bool>,
}

impl MoveCache {
    fn new(world: &World) -> Self {
        let mut by_room = vec![Vec::new(); world.rooms.len()];
        let mut occupied: Vec<HashMap<(i32, i32), Vec<usize>>> =
            vec![HashMap::new(); world.rooms.len()];
        let mut points = Vec::with_capacity(world.crew.len());
        for (index, crew) in world.crew.iter().enumerate() {
            let point = (crew.x, crew.y);
            points.push(point);
            if let Some(bucket) = by_room.get_mut(crew.room_id as usize) {
                bucket.push(index);
            }
            if let Some(map) = occupied.get_mut(crew.room_id as usize) {
                map.entry(point_key(point)).or_default().push(index);
            }
        }
        Self {
            by_room,
            points,
            spots: vec![None; world.rooms.len()],
            occupied,
            filled: vec![false; world.rooms.len()],
        }
    }

    fn spots(&mut self, world: &World, room_id: u32) -> &StandSpots {
        let index = room_id as usize;
        if index >= self.spots.len() {
            self.spots.resize(index + 1, None);
        }
        if self.spots[index].is_none() {
            if let Some(room) = world.rooms.get(index) {
                let doorway = doorway_midpoint(world, room_id);
                self.spots[index] = Some(stand_spots(room.kind, &room.polygon, doorway));
            } else {
                self.spots[index] = Some(StandSpots {
                    beds: 0,
                    points: Vec::new(),
                });
            }
        }
        self.spots[index].as_ref().expect("stand spots")
    }

    fn living_other_at(
        &self,
        world: &World,
        room_id: u32,
        except: usize,
        point: (f32, f32),
    ) -> Option<usize> {
        self.by_room
            .get(room_id as usize)?
            .iter()
            .copied()
            .find(|&index| {
                index != except
                    && world.crew.get(index).is_some_and(is_alive)
                    && self
                        .points
                        .get(index)
                        .is_some_and(|other| same_point(*other, point))
            })
    }

    fn taken_by_other(&self, room_id: u32, except: usize, point: (f32, f32)) -> bool {
        let Some(map) = self.occupied.get(room_id as usize) else {
            return false;
        };
        let (kx, ky) = point_key(point);
        for dx in -2..=2 {
            for dy in -2..=2 {
                let Some(members) = map.get(&(kx + dx, ky + dy)) else {
                    continue;
                };
                if members.iter().copied().any(|index| {
                    index != except
                        && self
                            .points
                            .get(index)
                            .is_some_and(|other| same_point(*other, point))
                }) {
                    return true;
                }
            }
        }
        false
    }

    fn first_free_spot(
        &mut self,
        room_id: u32,
        except: usize,
        spots: &[(f32, f32)],
    ) -> Option<(f32, f32)> {
        if self.filled.get(room_id as usize).copied().unwrap_or(false) {
            return None;
        }
        let found = spots
            .iter()
            .copied()
            .find(|spot| !self.taken_by_other(room_id, except, *spot));
        if found.is_none() {
            if room_id as usize >= self.filled.len() {
                self.filled.resize(room_id as usize + 1, false);
            }
            if let Some(flag) = self.filled.get_mut(room_id as usize) {
                *flag = true;
            }
        }
        found
    }

    fn keeps_current(
        &self,
        room_id: u32,
        except: usize,
        spots: &StandSpots,
        polygon: &[[f32; 2]],
        current: (f32, f32),
    ) -> bool {
        if !polygon_contains(polygon, current.0, current.1)
            || self.taken_by_other(room_id, except, current)
        {
            return false;
        }
        let beds = &spots.points[..spots.beds];
        if beds.is_empty() {
            return true;
        }
        let on_bed = beds.iter().any(|bed| same_point(current, *bed));
        let free_bed = beds
            .iter()
            .any(|bed| !self.taken_by_other(room_id, except, *bed));
        on_bed || !free_bed
    }

    fn relocate(&mut self, index: usize, from: u32, to: u32, x: f32, y: f32) {
        let previous = self.points.get(index).copied().unwrap_or((x, y));
        if let Some(point) = self.points.get_mut(index) {
            *point = (x, y);
        }
        self.vacate(from, index, previous);
        if from != to || (self.is_stand_spot(from, previous) && !same_point(previous, (x, y))) {
            self.mark_open(from);
        }
        if from != to {
            self.mark_open(to);
            if let Some(bucket) = self.by_room.get_mut(from as usize) {
                bucket.retain(|&member| member != index);
            }
            if to as usize >= self.by_room.len() {
                self.by_room.resize(to as usize + 1, Vec::new());
            }
            if let Some(bucket) = self.by_room.get_mut(to as usize) {
                if !bucket.contains(&index) {
                    bucket.push(index);
                }
            }
        }
        self.occupy(to, index, (x, y));
    }

    fn occupy(&mut self, room_id: u32, index: usize, point: (f32, f32)) {
        if room_id as usize >= self.occupied.len() {
            self.occupied.resize(room_id as usize + 1, HashMap::new());
        }
        if let Some(map) = self.occupied.get_mut(room_id as usize) {
            let bucket = map.entry(point_key(point)).or_default();
            if !bucket.contains(&index) {
                bucket.push(index);
            }
        }
    }

    fn is_stand_spot(&self, room_id: u32, point: (f32, f32)) -> bool {
        self.spots
            .get(room_id as usize)
            .and_then(Option::as_ref)
            .is_none_or(|spots| spots.points.iter().any(|spot| same_point(*spot, point)))
    }

    fn mark_open(&mut self, room_id: u32) {
        if room_id as usize >= self.filled.len() {
            self.filled.resize(room_id as usize + 1, false);
        }
        if let Some(flag) = self.filled.get_mut(room_id as usize) {
            *flag = false;
        }
    }

    fn vacate(&mut self, room_id: u32, index: usize, point: (f32, f32)) {
        let Some(map) = self.occupied.get_mut(room_id as usize) else {
            return;
        };
        let key = point_key(point);
        if let Some(bucket) = map.get_mut(&key) {
            bucket.retain(|&member| member != index);
            if bucket.is_empty() {
                map.remove(&key);
            }
        }
    }
}

struct PathCache {
    rooms: usize,
    doors: usize,
    adj: Vec<Vec<u32>>,
    hops: HopCache,
}

impl PathCache {
    fn prepare(&mut self, rooms: usize, doors: &[Door]) {
        if self.rooms == rooms && self.doors == doors.len() && !self.adj.is_empty() {
            return;
        }
        self.rooms = rooms;
        self.doors = doors.len();
        self.adj = adjacency(doors, rooms);
        self.hops = HopCache::new(rooms);
    }
}

thread_local! {
    static PATH_CACHE: RefCell<PathCache> = const {
        RefCell::new(PathCache {
            rooms: 0,
            doors: 0,
            adj: Vec::new(),
            hops: HopCache {
                slots: Vec::new(),
                order: VecDeque::new(),
            },
        })
    };
}

fn with_path_cache<R>(
    rooms: usize,
    doors: &[Door],
    run: impl FnOnce(&[Vec<u32>], &mut HopCache) -> R,
) -> R {
    PATH_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.prepare(rooms, doors);
        let PathCache { adj, hops, .. } = &mut *cache;
        run(adj, hops)
    })
}

/// Keep fewer distance vectors than rooms. Night movement asks for thousands of
/// cabin destinations, and a full vector for every room would grow with rooms squared.
const HOP_CACHE_LIMIT: usize = 3072;

struct HopCache {
    slots: Vec<Option<Vec<u16>>>,
    order: VecDeque<u32>,
}

impl HopCache {
    fn new(rooms: usize) -> Self {
        Self {
            slots: vec![None; rooms],
            order: VecDeque::new(),
        }
    }

    #[cfg(test)]
    fn cached(&self) -> usize {
        self.order.len()
    }

    fn distances(&mut self, adj: &[Vec<u32>], from: u32) -> &[u16] {
        let index = from as usize;
        if index >= self.slots.len() {
            self.slots.resize(index + 1, None);
        }
        if self.slots[index].is_none() {
            while self.order.len() >= HOP_CACHE_LIMIT {
                if let Some(old) = self.order.pop_front() {
                    if let Some(slot) = self.slots.get_mut(old as usize) {
                        *slot = None;
                    }
                } else {
                    break;
                }
            }
            self.slots[index] = Some(hop_distances(adj, from));
            self.order.push_back(from);
        }
        self.slots[index].as_deref().unwrap_or(&[])
    }
}

fn hop_of(distances: &[u16], room_id: u32) -> Option<u32> {
    distances
        .get(room_id as usize)
        .copied()
        .filter(|distance| *distance != u16::MAX)
        .map(u32::from)
}

/// Full pace at health 1 and fatigue 0.
/// Health clamps from 0 to 1. One minus fatigue clamps from 0.2 to 1,
/// so fatigue 1 still walks and health 0 stays still.
fn walk_step_metres(health: f64, fatigue: f64) -> f32 {
    let health_scale = (health as f32).clamp(0.0, 1.0);
    let rested_scale = (1.0 - fatigue as f32).clamp(0.2, 1.0);
    WALK_PER_STEP * health_scale * rested_scale
}

/// Walk toward the doorway, then into the next room with whatever distance is left.
/// A stair has no shared edge, so that hop still aims at the room centre.
fn walk_through_door(
    x: &mut f32,
    y: &mut f32,
    doorway: Option<[f32; 2]>,
    tx: f32,
    ty: f32,
    mut budget: f32,
) -> bool {
    if let Some(door) = doorway {
        budget -= walk_toward(x, y, door[0], door[1], budget);
        let at_door = (*x - door[0]).hypot(*y - door[1]) <= 0.08;
        if !at_door {
            return false;
        }
        let _ = walk_toward(x, y, tx, ty, budget);
        return true;
    }
    let _ = walk_toward(x, y, tx, ty, budget);
    (*x - tx).hypot(*y - ty) <= 0.08
}

fn walk_toward(x: &mut f32, y: &mut f32, tx: f32, ty: f32, budget: f32) -> f32 {
    if budget <= 0.0 {
        return 0.0;
    }
    let dx = tx - *x;
    let dy = ty - *y;
    let distance = (dx * dx + dy * dy).sqrt();
    if distance <= budget + 0.05 {
        *x = tx;
        *y = ty;
        distance
    } else if distance > f32::EPSILON {
        let scale = budget / distance;
        *x += dx * scale;
        *y += dy * scale;
        budget
    } else {
        0.0
    }
}

fn same_point(left: (f32, f32), right: (f32, f32)) -> bool {
    (left.0 - right.0).abs() <= POINT_SHARE_M && (left.1 - right.1).abs() <= POINT_SHARE_M
}

fn next_stroll_spot(
    spots: &[(f32, f32)],
    current: (f32, f32),
    crew_id: u32,
    minute: u32,
    occupied: impl Fn((f32, f32)) -> bool,
) -> Option<(f32, f32)> {
    if spots.is_empty() {
        return None;
    }
    let start = (crew_id as usize).wrapping_add(minute as usize) % spots.len();
    let ordered = (0..spots.len()).map(|offset| spots[(start + offset) % spots.len()]);
    ordered
        .clone()
        .find(|spot| !same_point(*spot, current) && !occupied(*spot))
        .or_else(|| ordered.into_iter().find(|spot| !same_point(*spot, current)))
}

fn point_taken(point: (f32, f32), occupied: &[(f32, f32)]) -> bool {
    occupied.iter().any(|other| same_point(point, *other))
}

fn polygon_contains(polygon: &[[f32; 2]], x: f32, y: f32) -> bool {
    let hull: Vec<Vec2> = polygon
        .iter()
        .map(|point| Vec2::new(point[0], point[1]))
        .collect();
    point_in_polygon(Vec2::new(x, y), &hull)
}

fn polygon_bounds(polygon: &[[f32; 2]]) -> (f32, f32, f32, f32) {
    let mut x0 = f32::MAX;
    let mut y0 = f32::MAX;
    let mut x1 = f32::MIN;
    let mut y1 = f32::MIN;
    for point in polygon {
        x0 = x0.min(point[0]);
        y0 = y0.min(point[1]);
        x1 = x1.max(point[0]);
        y1 = y1.max(point[1]);
    }
    (x0, y0, x1, y1)
}

#[derive(Clone)]
struct StandSpots {
    beds: usize,
    points: Vec<(f32, f32)>,
}

/// Bed centres first, then a grid inside the room.
fn stand_spots(kind: RoomKind, polygon: &[[f32; 2]], doorway: Option<[f32; 2]>) -> StandSpots {
    let hull = polygon_hull(polygon);
    let mut points = Vec::new();
    if kind == RoomKind::Berth {
        for fitting in cabin_fittings(kind, polygon, doorway) {
            if fitting.kind == FittingKind::Bed {
                push_spot(&mut points, &hull, (fitting.center[0], fitting.center[1]));
            }
        }
    }
    let beds = points.len();
    let (x0, y0, x1, y1) = polygon_bounds(polygon);
    const MARGIN: f32 = 0.45;
    const STEPS: i32 = 9;
    let ix0 = x0 + MARGIN;
    let iy0 = y0 + MARGIN;
    let ix1 = x1 - MARGIN;
    let iy1 = y1 - MARGIN;
    if ix1 > ix0 && iy1 > iy0 {
        let span = (STEPS - 1) as f32;
        for row in 0..STEPS {
            for col in 0..STEPS {
                let x = ix0 + (ix1 - ix0) * (col as f32) / span;
                let y = iy0 + (iy1 - iy0) * (row as f32) / span;
                push_spot(&mut points, &hull, (x, y));
            }
        }
    }
    if points.is_empty() {
        points.push(polygon_centroid(polygon));
    }
    StandSpots { beds, points }
}

fn polygon_hull(polygon: &[[f32; 2]]) -> Vec<Vec2> {
    polygon
        .iter()
        .map(|point| Vec2::new(point[0], point[1]))
        .collect()
}

fn push_spot(spots: &mut Vec<(f32, f32)>, hull: &[Vec2], point: (f32, f32)) {
    if !point_in_polygon(Vec2::new(point.0, point.1), hull) || point_taken(point, spots) {
        return;
    }
    spots.push(point);
}

fn doorway_midpoint(world: &World, room_id: u32) -> Option<[f32; 2]> {
    let polygon = world.rooms.get(room_id as usize)?.polygon.clone();
    for door in &world.doors {
        let other_id = if door.from_room == room_id {
            door.to_room
        } else if door.to_room == room_id {
            door.from_room
        } else {
            continue;
        };
        let Some(other) = world.rooms.get(other_id as usize) else {
            continue;
        };
        if let Some(span) = shared_edge_span(&polygon, &other.polygon) {
            return Some(span.midpoint());
        }
    }
    None
}

fn adjacency(doors: &[Door], room_count: usize) -> Vec<Vec<u32>> {
    let mut adj = vec![Vec::new(); room_count];
    for door in doors {
        let from = door.from_room as usize;
        let to = door.to_room as usize;
        if from < room_count && to < room_count {
            adj[from].push(door.to_room);
            adj[to].push(door.from_room);
        }
    }
    for neighbors in &mut adj {
        neighbors.sort_unstable();
        neighbors.dedup();
    }
    adj
}

fn next_hop_cached(adj: &[Vec<u32>], from: u32, to: u32, hops: &mut HopCache) -> Option<u32> {
    if from == to || adj.is_empty() {
        return None;
    }
    let distances = hops.distances(adj, to);
    let here = hop_of(distances, from)?;
    if here == 0 {
        return None;
    }
    adj.get(from as usize)?
        .iter()
        .copied()
        .find(|&neighbor| hop_of(distances, neighbor) == Some(here - 1))
}

#[cfg(test)]
fn next_hop(adj: &[Vec<u32>], from: u32, to: u32) -> Option<u32> {
    if from == to || adj.is_empty() {
        return None;
    }
    let mut previous = vec![None; adj.len()];
    let mut queue = VecDeque::new();
    let start = from as usize;
    if start >= adj.len() || (to as usize) >= adj.len() {
        return None;
    }
    previous[start] = Some(from);
    queue.push_back(from);
    while let Some(node) = queue.pop_front() {
        if node == to {
            break;
        }
        for &neighbor in &adj[node as usize] {
            if previous[neighbor as usize].is_some() {
                continue;
            }
            previous[neighbor as usize] = Some(node);
            queue.push_back(neighbor);
        }
    }
    previous[to as usize]?;
    let mut cursor = to;
    loop {
        let parent = previous[cursor as usize]?;
        if parent == from {
            return Some(cursor);
        }
        if parent == cursor {
            return None;
        }
        cursor = parent;
    }
}

fn hop_distances(adj: &[Vec<u32>], from: u32) -> Vec<u16> {
    let mut distances = vec![u16::MAX; adj.len()];
    let start = from as usize;
    if start >= adj.len() {
        return distances;
    }
    let mut queue = VecDeque::new();
    distances[start] = 0;
    queue.push_back(from);
    while let Some(node) = queue.pop_front() {
        let distance = distances[node as usize];
        if distance == u16::MAX {
            continue;
        }
        for &neighbor in &adj[node as usize] {
            if distances[neighbor as usize] != u16::MAX {
                continue;
            }
            distances[neighbor as usize] = distance.saturating_add(1);
            queue.push_back(neighbor);
        }
    }
    distances
}

fn muster_point(world: &World, room_id: u32, occupied: &[(f32, f32)]) -> (f32, f32) {
    let (kind, polygon) = {
        let room = world.rooms.get(room_id as usize).expect("berth room");
        (room.kind, room.polygon.clone())
    };
    let doorway = doorway_midpoint(world, room_id);
    stand_spots(kind, &polygon, doorway)
        .points
        .into_iter()
        .find(|spot| !point_taken(*spot, occupied))
        .unwrap_or_else(|| polygon_centroid(&polygon))
}

fn muster(world: &World) -> Vec<CrewMember> {
    let roster = roster();
    let berths: Vec<u32> = world
        .rooms
        .iter()
        .filter(|room| room.kind == RoomKind::Berth)
        .map(|room| room.id)
        .collect();
    let fallback = berths.first().copied().unwrap_or(0);
    let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); 16];
    for station in &world.stations {
        let Some(room) = world.rooms.get(station.room_id as usize) else {
            continue;
        };
        let dept = department_for(room.kind);
        buckets[dept_index(dept) as usize].push(station.id);
    }
    let mut cursor = [0usize; 16];
    let mut watch_index = [0u32; 16];
    let mut taken: Vec<Vec<(f32, f32)>> = vec![Vec::new(); world.rooms.len()];
    let mut berth_fill = vec![0usize; world.rooms.len()];
    roster
        .into_iter()
        .enumerate()
        .map(|(index, (name, department, skill))| {
            let crew_hand = index < CREW_COUNT;
            let bucket = dept_index(department) as usize;
            let station_id = if !crew_hand || buckets[bucket].is_empty() {
                None
            } else {
                let pick = cursor[bucket] % buckets[bucket].len();
                cursor[bucket] += 1;
                Some(buckets[bucket][pick])
            };
            let offset = if crew_hand {
                let next = watch_index[bucket];
                watch_index[bucket] = next + 1;
                next
            } else {
                0
            };
            let berth_id = assign_berth(&berths, fallback, &berth_fill);
            if let Some(fill) = berth_fill.get_mut(berth_id as usize) {
                *fill += 1;
            }
            let deck = world.rooms.get(berth_id as usize).expect("berth room").deck;
            let occupied = taken.get(berth_id as usize).map_or(&[][..], Vec::as_slice);
            let (x, y) = muster_point(world, berth_id, occupied);
            if let Some(bucket) = taken.get_mut(berth_id as usize) {
                bucket.push((x, y));
            }
            CrewMember {
                id: index as u32,
                name,
                department,
                skill,
                room_id: berth_id,
                x,
                y,
                deck,
                hunger: 0.2,
                thirst: 0.2,
                fatigue: 0.15,
                health: 0.95,
                companionship: 0.5,
                activity: Activity::Idle,
                berth_id,
                station_id,
                watch_offset_min: (offset % 3) * 480,
            }
        })
        .collect()
}

fn assign_berth(berths: &[u32], fallback: u32, fill: &[usize]) -> u32 {
    if berths.is_empty() {
        return fallback;
    }
    berths
        .iter()
        .copied()
        .find(|id| fill.get(*id as usize).copied().unwrap_or(0) < SLEEPERS_PER_BERTH)
        .unwrap_or_else(|| berths[fill.iter().sum::<usize>() % berths.len()])
}

fn department_for(kind: RoomKind) -> Department {
    match kind {
        RoomKind::Engineering | RoomKind::Electrical => Department::Engineering,
        RoomKind::Desalination | RoomKind::WaterStore => Department::Water,
        RoomKind::WasteTreatment | RoomKind::Recycling => Department::Waste,
        RoomKind::Galley => Department::Galley,
        RoomKind::Bakery => Department::Bakery,
        RoomKind::Restaurant | RoomKind::Mess => Department::Service,
        RoomKind::Hydroponics => Department::Hydroponics,
        RoomKind::Fishing => Department::Fishing,
        RoomKind::Clinic
        | RoomKind::Infirmary
        | RoomKind::Emergency
        | RoomKind::OperatingTheatre
        | RoomKind::Pathology
        | RoomKind::Radiography => Department::Clinic,
        RoomKind::Carpentry => Department::Carpentry,
        RoomKind::Metalwork => Department::Metalwork,
        RoomKind::Sewing => Department::Sewing,
        RoomKind::Laundry => Department::Laundry,
        RoomKind::Bridge => Department::Bridge,
        RoomKind::Corridor
        | RoomKind::Stair
        | RoomKind::Berth
        | RoomKind::Head
        | RoomKind::ColdStore
        | RoomKind::DryStore
        | RoomKind::TimberStore
        | RoomKind::MetalStore
        | RoomKind::FuelStore => Department::Relief,
    }
}

fn dept_index(department: Department) -> u32 {
    match department {
        Department::Engineering => 0,
        Department::Water => 1,
        Department::Waste => 2,
        Department::Galley => 3,
        Department::Bakery => 4,
        Department::Service => 5,
        Department::Hydroponics => 6,
        Department::Fishing => 7,
        Department::Clinic => 8,
        Department::Carpentry => 9,
        Department::Metalwork => 10,
        Department::Sewing => 11,
        Department::Laundry => 12,
        Department::Bridge => 13,
        Department::Relief => 14,
    }
}

fn roster() -> Vec<(String, Department, Skill)> {
    const NAMES: [&str; 80] = [
        "Amina Okonkwo",
        "Jonas Berg",
        "Priya Nair",
        "Luis Ortega",
        "Hana Sato",
        "Erik Lind",
        "Mei Chen",
        "Omar Farouk",
        "Sofia Rossi",
        "Noah Keller",
        "Leila Haddad",
        "Ivan Petrov",
        "Chloe Martin",
        "Samir Rahman",
        "Elena Popov",
        "Thomas Wright",
        "Yara Hassan",
        "Felix Weber",
        "Ines Duarte",
        "Haruto Mori",
        "Greta Holm",
        "Mateo Silva",
        "Nia Mensah",
        "Paul Adler",
        "Rania Saleh",
        "Chris Novak",
        "Amara Diallo",
        "Hugo Bergstrom",
        "Fatima Zahra",
        "Owen Blake",
        "Sigrid Nilsen",
        "Kenji Arai",
        "Marta Costa",
        "David Levy",
        "Zola Mbatha",
        "Peter Novotny",
        "Aisha Bello",
        "Marko Ilic",
        "Nina Volkova",
        "James Carter",
        "Linh Tran",
        "Robert Meier",
        "Salma Idris",
        "Victor Almeida",
        "Emma Walsh",
        "Tariq Hassan",
        "Julia Berger",
        "Kwame Asante",
        "Helena Kranz",
        "Andre Dupont",
        "Noor Elamin",
        "Stefan Horvat",
        "Chioma Eze",
        "Martin Olsen",
        "Aya Nakamura",
        "Daniel Brooks",
        "Petra Horak",
        "Ibrahim Sane",
        "Laura Fischer",
        "Sven Lindholm",
        "Maya Kapoor",
        "George Hale",
        "Anika Bose",
        "Pavel Orlov",
        "Ruth Abebe",
        "Carlo Ricci",
        "Hanna Virtanen",
        "Yusuf Demir",
        "Clara Jensen",
        "Mohammed Ali",
        "Eva Horvath",
        "Benjamin Cole",
        "Nadia Farah",
        "Oscar Lindgren",
        "Irene Papas",
        "Samuel Boateng",
        "Freya Dahl",
        "Hassan Diallo",
        "Maria Santos",
        "Ida Berg",
    ];
    let plan = [
        (Department::Engineering, Skill::Engineering, 6u32),
        (Department::Water, Skill::Engineering, 4),
        (Department::Waste, Skill::Engineering, 4),
        (Department::Galley, Skill::Cooking, 6),
        (Department::Bakery, Skill::Baking, 4),
        (Department::Service, Skill::Cooking, 8),
        (Department::Hydroponics, Skill::Farming, 10),
        (Department::Fishing, Skill::Fishing, 4),
        (Department::Clinic, Skill::Medicine, 6),
        (Department::Carpentry, Skill::Carpentry, 4),
        (Department::Metalwork, Skill::Metalwork, 4),
        (Department::Sewing, Skill::Sewing, 4),
        (Department::Laundry, Skill::General, 3),
        (Department::Bridge, Skill::Seamanship, 4),
        (Department::Relief, Skill::General, 9),
    ];
    let mut people = Vec::with_capacity(POPULATION);
    let mut name_index = 0;
    for (department, skill, count) in plan {
        for _ in 0..count {
            people.push((NAMES[name_index].to_string(), department, skill));
            name_index += 1;
        }
    }
    debug_assert_eq!(people.len(), CREW_COUNT);
    for index in CREW_COUNT..POPULATION {
        people.push((
            format!("Passenger {index:04}"),
            Department::Relief,
            Skill::General,
        ));
    }
    debug_assert_eq!(people.len(), POPULATION);
    people
}

#[cfg(test)]
mod tests {
    use std::io::{self, Write};
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::fittings::{cabin_fittings, fitting_inside_room, FittingKind};
    use crate::format_unix_utc;
    use crate::geom::{polygon_centroid, segment_crosses_span, shared_edge_span};
    use crate::hull::{point_in_polygon, point_on_deck};
    use crate::kinds::RoomKind;
    use glam::Vec2;

    #[test]
    fn every_kind_sits_inside_its_hull() {
        let world = World::generate(1, 1_700_000_000).expect("layout");
        assert_eq!(world.crew.len(), POPULATION);
        for kind in RoomKind::ALL {
            assert!(
                world.rooms.iter().any(|room| room.kind == kind),
                "missing {kind:?}"
            );
        }
        for room in &world.rooms {
            for point in &room.polygon {
                assert!(
                    point_on_deck(room.deck as usize, Vec2::new(point[0], point[1])),
                    "{} is outside the hull",
                    room.name
                );
            }
        }
        let stair = world
            .rooms
            .iter()
            .find(|room| room.kind == RoomKind::Stair)
            .unwrap();
        let reachable = reachable_from(&world, stair.id);
        assert_eq!(
            reachable,
            world.rooms.len(),
            "disconnected: {}",
            unreachable_names(&world, stair.id).join(", ")
        );
    }

    #[test]
    fn power_serves_clinic_before_hydro_and_desal() {
        let served = allocate_power(
            1.0,
            &[
                (PowerClass::Hydroponics, 0.5),
                (PowerClass::Clinic, 0.4),
                (PowerClass::Desalination, 0.5),
                (PowerClass::Galley, 0.4),
            ],
        );
        assert!((served[1] - 0.4).abs() < 1e-9);
        assert!((served[3] - 0.4).abs() < 1e-9);
        assert!((served[2] - 0.2).abs() < 1e-9);
        assert!(served[0] < 1e-9);
    }

    #[test]
    fn running_ship_throttles_hydroponics_before_the_clinic() {
        let mut world = World::generate(2, 1_700_000_000).expect("layout");
        world.solar_kw = 1.8;
        world.support.switchgear_ok = false;
        for engine in &mut world.support.engines {
            engine.online = false;
        }
        assert!(world.power.hydro_demanded == 0.0 || world.crops.len() >= 4);
        world.step();
        assert!(world.crops.len() >= 4);
        assert!(world.power.hydro_demanded > world.power.clinic_demanded);
        assert!((world.power.clinic_served - world.power.clinic_demanded).abs() < 1e-6);
        assert!(world.power.hydro_served + 1e-6 < world.power.hydro_demanded);
        assert!(world.power.hvac_served + 1e-6 >= world.power.clinic_served);
    }

    #[test]
    fn a_hungry_crew_member_eats() {
        let mut world = World::generate(3, 1_700_000_000).expect("layout");
        let mess = world.first_room(RoomKind::Mess).expect("mess");
        let room = world.rooms[mess as usize].clone();
        let (x, y) = polygon_centroid(&room.polygon);
        world.crew[0].room_id = mess;
        world.crew[0].deck = room.deck;
        world.crew[0].x = x;
        world.crew[0].y = y;
        world.crew[0].hunger = 0.95;
        world.add_stock(mess, Good::MealKg, 2.0);
        let before = world.total(Good::MealKg);
        world.step();
        assert!(
            world.crew[0].hunger < 0.7,
            "hunger {}",
            world.crew[0].hunger
        );
        assert!(world.total(Good::MealKg) < before);
    }

    #[test]
    fn hunger_and_thirst_deaths_are_logged() {
        let start = 1_700_000_000;
        let mut world = World::generate(11, start).expect("layout");
        let starved = world.crew[0].name.clone();
        let starved_id = world.crew[0].id;
        let dehydrated = world.crew[1].name.clone();
        let dehydrated_id = world.crew[1].id;
        let critical = world.crew[2].name.clone();
        let both = world.crew[3].name.clone();
        world.crew[0].hunger = 1.0;
        world.crew[0].thirst = 0.0;
        world.crew[0].health = 1e-6;
        world.crew[1].hunger = 0.0;
        world.crew[1].thirst = 1.0;
        world.crew[1].health = 1e-6;
        world.crew[2].hunger = 1.0;
        world.crew[2].thirst = 0.0;
        world.crew[2].health = 0.55;
        world.crew[3].hunger = 1.0;
        world.crew[3].thirst = 1.0;
        world.crew[3].health = 1e-6;
        let sim_unix = start + STEP_SECONDS;
        let logs = capture_life_logs(|| {
            world.step();
            world.step();
        });
        assert_eq!(world.crew.len(), POPULATION);
        assert!(world.crew[0].health <= 0.0);
        assert!(world.crew[1].health <= 0.0);
        assert!(world.crew[2].health > 0.0 && world.crew[2].health < 0.55);
        assert!(world.crew[3].health <= 0.0);
        assert_logged(
            &logs,
            "died",
            &starved,
            &[
                "died from hunger;",
                "cause=\"hunger\"",
                "crew member stays aboard",
                &format!("crew_id={starved_id}"),
                &format!("sim_unix={sim_unix}"),
                &format!("sim_utc=\"{}\"", format_unix_utc(sim_unix)),
            ],
        );
        assert_logged(
            &logs,
            "died",
            &dehydrated,
            &[
                "died from thirst;",
                "cause=\"thirst\"",
                "crew member stays aboard",
                &format!("crew_id={dehydrated_id}"),
                &format!("sim_unix={sim_unix}"),
            ],
        );
        assert_logged(
            &logs,
            "critical",
            &critical,
            &["health fell below 0.55 from hunger", "cause=\"hunger\""],
        );
        assert_logged(
            &logs,
            "died",
            &both,
            &[
                "died from hunger and thirst;",
                "cause=\"hunger_and_thirst\"",
                &format!("sim_unix={sim_unix}"),
            ],
        );
        assert_eq!(count_life(&logs, "died from hunger;"), 1);
        assert_eq!(count_life(&logs, "died from thirst;"), 1);
        assert_eq!(count_life(&logs, "cause=\"hunger_and_thirst\""), 1);
    }

    #[test]
    fn eating_drinking_and_shortages_are_logged() {
        let start = 1_700_000_000;
        let mut world = World::generate(12, start).expect("layout");
        let mess = world.first_room(RoomKind::Mess).expect("mess");
        let water = world.first_room(RoomKind::WaterStore).expect("water");
        place(&mut world, 0, mess);
        place(&mut world, 1, mess);
        place(&mut world, 3, water);
        world.stocks.retain(|stock| {
            !matches!(
                stock.good,
                Good::MealKg | Good::BreadKg | Good::FishKg | Good::VegetablesKg
            )
        });
        world.add_stock(mess, Good::MealKg, 0.50);
        world.stocks.retain(|stock| stock.good != Good::WaterL);
        world.add_stock(water, Good::WaterL, 0.20);
        for crew in &mut world.crew {
            crew.hunger = 0.2;
            crew.thirst = 0.2;
        }
        world.crew[0].hunger = 0.95;
        world.crew[1].hunger = 0.95;
        world.crew[2].hunger = 0.85;
        world.crew[3].thirst = 0.50;
        world.crew[4].thirst = 0.50;
        let fed = world.crew[0].name.clone();
        let missed = world.crew[1].name.clone();
        let onset = world.crew[2].name.clone();
        let drinker = world.crew[3].name.clone();
        let meals_before = world.total(Good::MealKg);
        let water_before = world.total(Good::WaterL);
        let logs = capture_life_logs(|| world.step());
        assert!(
            world.crew[0].hunger < 0.7,
            "hunger {}",
            world.crew[0].hunger
        );
        assert!(
            world.crew[1].hunger > 0.9,
            "missed {}",
            world.crew[1].hunger
        );
        assert!(world.total(Good::MealKg) < meals_before);
        assert!(world.total(Good::WaterL) < water_before);
        assert_logged(
            &logs,
            "ate",
            &fed,
            &[
                "ate 0.45 kg of meals",
                &format!("sim_unix={}", start + STEP_SECONDS),
            ],
        );
        assert_logged(&logs, "hunger_eased", &fed, &["after eating"]);
        assert!(
            !logs.lines().any(|line| {
                line.contains("ate:") && line.contains(&format!("name=\"{missed}\""))
            }),
            "the crew member who missed a meal was logged as eating\n{logs}"
        );
        assert_logged(&logs, "starving", &onset, &["hunger rose above 0.85"]);
        assert_logged(&logs, "drank", &drinker, &["drank 0.12 L of water"]);
        assert_ship_logged(
            &logs,
            "meals_exhausted",
            &["fell below one 0.45 kg portion", "1 crew missed a meal"],
        );
        assert_ship_logged(&logs, "water_exhausted", &["fell below one 0.12 L drink"]);
    }

    #[test]
    fn a_hungry_person_eats_fish_when_meals_are_gone() {
        let mut world = World::generate(32, 1_700_000_000).expect("layout");
        let mess = world.first_room(RoomKind::Mess).expect("mess");
        let cold = world.first_room(RoomKind::ColdStore).expect("cold store");
        place(&mut world, 0, mess);
        world
            .stocks
            .retain(|stock| stock.good != Good::MealKg && stock.good != Good::FishKg);
        let bakery_bread = world.total(Good::BreadKg);
        world.add_stock(mess, Good::BreadKg, BREAD_BITE_KG);
        world.add_stock(mess, Good::FishKg, 1.0);
        world.add_stock(cold, Good::FishKg, 1.0);
        for crew in &mut world.crew {
            crew.hunger = 0.2;
            crew.thirst = 0.2;
            crew.health = 1.0;
        }
        world.crew[0].hunger = 0.95;
        only_one_in(&mut world, 0, mess);
        world.step();
        assert!(world.crew[0].hunger < 0.95);
        assert!((qty_in(&world, mess, Good::BreadKg)).abs() < 1e-9);
        assert!((world.total(Good::BreadKg) - bakery_bread).abs() < 1e-9);
        assert!((qty_in(&world, mess, Good::FishKg) - 1.0).abs() < 1e-9);

        world.crew[0].hunger = 0.95;
        only_one_in(&mut world, 0, mess);
        let days_before = world.delta().totals.food_days;
        world.step();
        assert!(world.crew[0].hunger < 0.95);
        assert!(world.total(Good::MealKg) < MEAL_PORTION_KG);
        assert!((qty_in(&world, mess, Good::FishKg) - (1.0 - STORED_BITE_KG)).abs() < 1e-9);
        assert!((qty_in(&world, cold, Good::FishKg) - 1.0).abs() < 1e-9);
        assert!(world.delta().totals.food_days < days_before);

        world
            .stocks
            .retain(|stock| stock.good != Good::FishKg || stock.room_id != mess);
        world.crew[0].hunger = 0.95;
        only_one_in(&mut world, 0, mess);
        world.step();
        assert!(world.crew[0].hunger < 0.95);
        assert!((qty_in(&world, cold, Good::FishKg) - (1.0 - STORED_BITE_KG)).abs() < 1e-9);

        world.stocks.retain(|stock| stock.good != Good::FishKg);
        let vegetables_before = qty_in(&world, cold, Good::VegetablesKg);
        world.crew[0].hunger = 0.95;
        only_one_in(&mut world, 0, mess);
        world.step();
        assert!(world.crew[0].hunger < 0.95);
        assert!(
            (qty_in(&world, cold, Good::VegetablesKg) - (vegetables_before - STORED_BITE_KG)).abs()
                < 1e-9
        );
    }

    #[test]
    fn perishables_spoil_outside_the_cold_store() {
        let start =
            crate::unix_at_florida_minute(2026, 1, 15, 23 * 60 + 59).expect("florida 23:59");
        let mut world = World::generate(33, start).expect("layout");
        let galley = world.first_room(RoomKind::Galley).expect("galley");
        let cold = world.first_room(RoomKind::ColdStore).expect("cold store");
        world.stocks.retain(|stock| stock.good != Good::MealKg);
        world.add_stock(galley, Good::MealKg, 50.0);
        for crew in &mut world.crew {
            crew.hunger = 0.0;
            crew.thirst = 0.0;
        }
        let bakery = world.first_room(RoomKind::Bakery).expect("bakery");
        let meals_before = qty_in(&world, galley, Good::MealKg);
        let fish_before = qty_in(&world, cold, Good::FishKg);
        let bread_before = qty_in(&world, bakery, Good::BreadKg);
        let vegetables_before = qty_in(&world, cold, Good::VegetablesKg);
        let garments_before = world.total(Good::GarmentKg);
        assert!(meals_before > 0.0 && fish_before > 0.0 && bread_before > 0.0);
        world.step();
        assert_eq!(minute_of_day(world.last_tick_unix), 0);
        let meals_after = qty_in(&world, galley, Good::MealKg);
        assert!((qty_in(&world, cold, Good::FishKg) - fish_before).abs() < 1e-9);
        assert!((qty_in(&world, cold, Good::VegetablesKg) - vegetables_before).abs() < 1e-9);
        assert!((meals_after - meals_before * (1.0 - crate::processes::MEAL_SPOIL)).abs() < 1e-6);
        assert!(
            (qty_in(&world, bakery, Good::BreadKg)
                - bread_before * (1.0 - crate::processes::BREAD_SPOIL))
                .abs()
                < 1e-6
        );
        assert!(world.total(Good::CompostKg) > 0.0);
        assert!(meals_after < meals_before);
        let worn = garments_before * 0.002;
        assert!((world.total(Good::GarmentKg) - (garments_before - worn)).abs() < 1e-6);
    }

    #[test]
    fn clinic_treats_only_with_a_medic() {
        let mut world = World::generate(31, 1_700_000_000).expect("layout");
        let clinic = world.first_room(RoomKind::Clinic).expect("clinic");
        let medic = world
            .crew
            .iter()
            .position(|crew| crew.skill == Skill::Medicine)
            .expect("medic");
        place(&mut world, 0, clinic);
        world.stocks.retain(|stock| stock.good != Good::MedicalKg);
        world.add_stock(clinic, Good::MedicalKg, 1.0);
        world.crew[0].hunger = 0.0;
        world.crew[0].thirst = 0.0;
        world.crew[0].health = 0.5;
        world.step();
        assert!((world.crew[0].health - 0.5).abs() < 1e-12);
        assert!((world.total(Good::MedicalKg) - 1.0).abs() < 1e-12);

        seat(&mut world, clinic, &[0, medic]);
        watch(&mut world, medic, false);
        world.crew[0].health = 0.5;
        world.step();
        assert!((world.crew[0].health - 0.5).abs() < 1e-12);
        assert!((world.total(Good::MedicalKg) - 1.0).abs() < 1e-12);

        seat(&mut world, clinic, &[0, medic]);
        watch(&mut world, medic, true);
        world.crew[0].health = 0.5;
        world.step();
        assert!((world.crew[0].health - 0.55).abs() < 1e-12);
        assert!((world.total(Good::MedicalKg) - 0.98).abs() < 1e-9);

        seat(&mut world, clinic, &[0, medic]);
        watch(&mut world, medic, true);
        world.crew[0].health = 0.55;
        let held = world.total(Good::MedicalKg);
        world.step();
        assert!((world.crew[0].health - 0.55).abs() < 1e-12);
        assert!((world.total(Good::MedicalKg) - held).abs() < 1e-9);

        seat(&mut world, clinic, &[0, medic]);
        watch(&mut world, medic, true);
        world.crew[0].health = 0.0;
        let held = world.total(Good::MedicalKg);
        world.step();
        assert!(world.crew[0].health <= 0.0);
        assert!((world.total(Good::MedicalKg) - held).abs() < 1e-9);

        let infirmary = world.first_room(RoomKind::Infirmary).expect("infirmary");
        place(&mut world, 0, infirmary);
        place(&mut world, medic, infirmary);
        watch(&mut world, medic, true);
        world.crew[0].health = 0.4;
        let held = world.total(Good::MedicalKg);
        world.step();
        assert!((world.crew[0].health - 0.4).abs() < 1e-12);
        assert!((world.total(Good::MedicalKg) - held).abs() < 1e-9);
    }

    #[test]
    fn hospital_deck_holds_the_wards_and_treats_at_night() {
        let mut world = World::generate(31, 1_700_000_000).expect("layout");
        assert_eq!(
            world
                .rooms
                .iter()
                .filter(|room| room.kind == RoomKind::OperatingTheatre)
                .count(),
            5
        );
        assert!(world
            .rooms
            .iter()
            .any(|room| room.deck == 3 && room.name == "Emergency Centre"));
        assert!(world
            .rooms
            .iter()
            .any(|room| room.deck == 3 && room.name == "Pathology lab"));
        for name in ["X-ray", "Ultrasound", "MRI"] {
            assert!(
                world
                    .rooms
                    .iter()
                    .any(|room| room.deck == 3 && room.name == name),
                "{name} missing"
            );
        }
        let beds: usize = world
            .rooms
            .iter()
            .filter(|room| room.kind == RoomKind::Infirmary)
            .map(|room| {
                cabin_fittings(room.kind, &room.polygon, None)
                    .iter()
                    .filter(|fitting| fitting.kind == FittingKind::Bed)
                    .count()
            })
            .sum();
        assert_eq!(beds, 100);
        let berths = world
            .rooms
            .iter()
            .filter(|room| room.kind == RoomKind::Berth)
            .count();
        assert!(
            berths * crate::SLEEPERS_PER_BERTH >= crate::POPULATION,
            "berths {berths} cannot sleep the ship"
        );

        let night = crate::unix_at_florida_minute(2026, 12, 28, 2 * 60).expect("florida night");
        world.last_tick_unix = night - crate::STEP_SECONDS;
        let emergency = world
            .rooms
            .iter()
            .find(|room| room.name == "Emergency Centre")
            .map(|room| room.id)
            .expect("emergency");
        let medic = world
            .crew
            .iter()
            .position(|crew| crew.skill == Skill::Medicine)
            .expect("medic");
        world.stocks.retain(|stock| stock.good != Good::MedicalKg);
        world.add_stock(emergency, Good::MedicalKg, 1.0);
        seat(&mut world, emergency, &[0, medic]);
        watch(&mut world, medic, true);
        world.crew[0].hunger = 0.0;
        world.crew[0].thirst = 0.0;
        world.crew[0].health = 0.5;
        world.step();
        assert!((world.crew[0].health - 0.55).abs() < 1e-12);
        assert!((world.total(Good::MedicalKg) - 0.98).abs() < 1e-9);
    }

    #[test]
    fn a_dead_patient_is_not_revived() {
        let mut world = World::generate(13, 1_700_000_000).expect("layout");
        let clinic = world.first_room(RoomKind::Clinic).expect("clinic");
        place(&mut world, 0, clinic);
        world.stocks.retain(|stock| stock.good != Good::MedicalKg);
        world.add_stock(clinic, Good::MedicalKg, 0.05);
        world.crew[0].hunger = 0.0;
        world.crew[0].thirst = 0.0;
        world.crew[0].health = 0.0;
        let logs = capture_life_logs(|| {
            world.step();
            world.step();
        });
        assert!(world.crew[0].health <= 0.0);
        assert!((world.total(Good::MedicalKg) - 0.05).abs() < 1e-12);
        assert_eq!(count_life(&logs, "revived:"), 0);
        assert!(!logs.contains("treated:"));
        assert!(!logs.contains("medical_exhausted"));
        assert!(!logs.contains("died:"));
    }

    #[test]
    fn watches_cover_galley_clinic_and_bridge() {
        let world = World::generate(9, 1_700_000_000).expect("layout");
        for department in [Department::Galley, Department::Clinic, Department::Bridge] {
            let count = world
                .crew
                .iter()
                .filter(|crew| crew.department == department)
                .count();
            assert!(count >= 3, "{department:?} has {count}");
        }
        let mut departments = Vec::new();
        for crew in &world.crew {
            if !departments.contains(&crew.department) {
                departments.push(crew.department);
            }
        }
        for department in departments {
            let crew: Vec<_> = world
                .crew
                .iter()
                .filter(|crew| crew.department == department)
                .collect();
            if crew.len() < 3 {
                continue;
            }
            for minute in [0, 480, 960] {
                assert!(
                    crew.iter()
                        .any(|member| on_shift(member.watch_offset_min, minute)),
                    "{department:?} has nobody on shift at minute {minute}"
                );
            }
        }
    }

    #[test]
    fn hunger_and_thirst_pull_a_living_person_off_station() {
        let mut world = World::generate(10, 1_700_000_000).expect("layout");
        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        let on = on_watch(minute);
        let off = off_watch(minute);
        for crew in &mut world.crew {
            crew.watch_offset_min = off;
            crew.hunger = 0.2;
            crew.thirst = 0.2;
            crew.health = 1.0;
            crew.fatigue = 0.0;
        }
        let hungry = world
            .crew
            .iter()
            .position(|crew| crew.department == Department::Bridge && crew.station_id.is_some())
            .expect("bridge watch");
        let station_room = {
            let station_id = world.crew[hungry].station_id.expect("station");
            world.stations[station_id as usize].room_id
        };
        place(&mut world, hungry, station_room);
        world.crew[hungry].watch_offset_min = on;
        world.crew[hungry].hunger = 0.95;
        world.crew[hungry].thirst = 0.2;
        world.crew[hungry].health = 1.0;
        let goal = goal_of(&world, &world.crew[hungry], minute);
        assert_ne!(goal, station_room);
        let goal_kind = world.rooms[goal as usize].kind;
        assert!(
            matches!(
                goal_kind,
                RoomKind::Mess | RoomKind::Restaurant | RoomKind::Galley
            ),
            "hungry crew walked toward {goal_kind:?}"
        );

        let thirsty = world
            .crew
            .iter()
            .position(|crew| crew.department == Department::Fishing)
            .expect("fisher");
        let fishing = world.first_room(RoomKind::Fishing).expect("fishing");
        place(&mut world, thirsty, fishing);
        world.crew[thirsty].thirst = 0.95;
        world.crew[thirsty].hunger = 0.2;
        world.crew[thirsty].health = 1.0;
        let thirst_before = world.crew[thirsty].thirst;
        world.step();
        assert!(
            world.crew[thirsty].thirst + 1e-9 >= thirst_before,
            "thirst {thirst_before} -> {}",
            world.crew[thirsty].thirst
        );
    }

    #[test]
    fn clinic_revival_does_not_raise_the_dead() {
        let start = 1_700_000_000;
        let mut world = World::generate(13, start).expect("layout");
        let clinic = world.first_room(RoomKind::Clinic).expect("clinic");
        place(&mut world, 0, clinic);
        world.stocks.retain(|stock| stock.good != Good::MedicalKg);
        world.add_stock(clinic, Good::MedicalKg, 0.05);
        world.crew[0].hunger = 0.0;
        world.crew[0].thirst = 0.0;
        world.crew[0].health = 0.0;
        let room_id = world.crew[0].room_id;
        let x = world.crew[0].x;
        let y = world.crew[0].y;
        let medical = world.total(Good::MedicalKg);
        let logs = capture_life_logs(|| {
            world.step();
            world.step();
        });
        assert_eq!(world.crew[0].health, 0.0);
        assert_eq!(world.crew[0].room_id, room_id);
        assert_eq!(world.crew[0].x, x);
        assert_eq!(world.crew[0].y, y);
        assert_eq!(world.total(Good::MedicalKg), medical);
        assert!(!logs.contains("revived:"));
        assert!(!logs.contains("died:"));

        let medic = world
            .crew
            .iter()
            .enumerate()
            .find_map(|(index, crew)| (index > 1 && crew.skill == Skill::Medicine).then_some(index))
            .expect("medic");
        for index in 0..world.crew.len() {
            if index == 0 || index == 1 || index == medic {
                continue;
            }
            if world.crew[index].room_id == clinic {
                let berth = world.crew[index].berth_id;
                place(&mut world, index, berth);
            }
        }
        place(&mut world, medic, clinic);
        watch(&mut world, medic, true);
        place(&mut world, 1, clinic);
        world.crew[1].hunger = 0.0;
        world.crew[1].thirst = 0.0;
        world.crew[1].health = 0.5;
        let patient = world.crew[1].name.clone();
        let logs = capture_life_logs(|| world.step());
        let expected = (0.5_f64 + 0.05).min(1.0);
        assert!((world.crew[1].health - expected).abs() < 1e-12);
        assert_eq!(world.crew[0].health, 0.0);
        assert_eq!(world.crew[0].room_id, room_id);
        assert_eq!(world.crew[0].x, x);
        assert_eq!(world.crew[0].y, y);
        assert!((world.total(Good::MedicalKg) - (medical - 0.02)).abs() < 1e-9);
        assert_logged(
            &logs,
            "treated",
            &patient,
            &[
                "treatment raised health from 0.500",
                &format!("sim_unix={}", world.last_tick_unix),
            ],
        );
        assert!(!logs.contains("revived:"));
    }

    #[test]
    fn a_dead_crew_member_stays_put_and_is_not_revived() {
        let mut world = World::generate(14, 1_700_000_000).expect("layout");
        let clinic = world.first_room(RoomKind::Clinic).expect("clinic");
        place(&mut world, 0, clinic);
        world.stocks.retain(|stock| stock.good != Good::MedicalKg);
        world.add_stock(clinic, Good::MedicalKg, 1.0);
        world.crew[0].health = 0.0;
        world.crew[1].health = 0.0;
        let id = world.crew[0].id;
        let room_id = world.crew[0].room_id;
        let x = world.crew[0].x;
        let y = world.crew[0].y;
        let berth = world.crew[1].room_id;
        let berth_x = world.crew[1].x;
        let berth_y = world.crew[1].y;
        let medical = world.total(Good::MedicalKg);
        let logs = capture_life_logs(|| {
            world.step();
            world.step();
        });
        assert_eq!(world.crew.len(), POPULATION);
        assert_eq!(world.crew[0].id, id);
        assert_eq!(world.crew[0].health, 0.0);
        assert_eq!(world.crew[0].room_id, room_id);
        assert_eq!(world.crew[0].x, x);
        assert_eq!(world.crew[0].y, y);
        assert_eq!(world.crew[1].health, 0.0);
        assert_eq!(world.crew[1].room_id, berth);
        assert_eq!(world.crew[1].x, berth_x);
        assert_eq!(world.crew[1].y, berth_y);
        assert_ne!(berth, clinic);
        assert_eq!(world.total(Good::MedicalKg), medical);
        assert_ne!(world.crew[0].activity, Activity::Eating);
        assert_ne!(world.crew[0].activity, Activity::Treating);
        assert!(!logs.contains("revived:"));
    }

    #[test]
    fn an_unstaffed_job_does_not_advance() {
        let mut world = World::generate(31, 1_700_000_000).expect("layout");
        let station = cook_station(&world);
        let cook = world
            .crew
            .iter()
            .position(|crew| crew.skill == Skill::Cooking)
            .expect("cook");
        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        let berth = world.crew[cook].berth_id;
        world.crew[cook].station_id = Some(station.id);
        world.crew[cook].watch_offset_min = on_shift_offset(minute);
        world.crew[cook].hunger = 0.0;
        world.crew[cook].thirst = 0.0;
        world.crew[cook].health = 1.0;
        place(&mut world, cook, berth);
        let elapsed = recipe(RecipeId::CookMeal).duration_seconds - 30.0;
        let job_id = world.next_job_id;
        world.next_job_id += 1;
        world.jobs.push(Job {
            id: job_id,
            station_id: station.id,
            recipe: RecipeId::CookMeal,
            elapsed_seconds: elapsed,
        });
        let meals = world.total(Good::MealKg);
        world.step();
        let job = world
            .jobs
            .iter()
            .find(|job| job.id == job_id)
            .expect("paused job");
        assert!((job.elapsed_seconds - elapsed).abs() < 1e-9);
        assert!((world.total(Good::MealKg) - meals).abs() < 1e-9);

        let mut dead = World::generate(32, 1_700_000_000).expect("layout");
        let station = cook_station(&dead);
        let cook = dead
            .crew
            .iter()
            .position(|crew| crew.skill == Skill::Cooking)
            .expect("cook");
        let minute = minute_of_day(dead.last_tick_unix + STEP_SECONDS);
        dead.crew[cook].station_id = Some(station.id);
        dead.crew[cook].watch_offset_min = on_shift_offset(minute);
        dead.crew[cook].hunger = 0.0;
        dead.crew[cook].thirst = 0.0;
        dead.crew[cook].health = 0.0;
        place(&mut dead, cook, station.room_id);
        let job_id = dead.next_job_id;
        dead.next_job_id += 1;
        dead.jobs.push(Job {
            id: job_id,
            station_id: station.id,
            recipe: RecipeId::CookMeal,
            elapsed_seconds: elapsed,
        });
        let meals = dead.total(Good::MealKg);
        dead.step();
        let job = dead
            .jobs
            .iter()
            .find(|job| job.id == job_id)
            .expect("dead cook does not finish the batch");
        assert!((job.elapsed_seconds - elapsed).abs() < 1e-9);
        assert!((dead.total(Good::MealKg) - meals).abs() < 1e-9);
    }

    #[test]
    fn two_cooks_finish_faster_than_one() {
        let base = World::generate(33, 1_700_000_000).expect("layout");
        let (one, activity) = staffed_cook_minute(&base, 1, 0.0, 1.0, Skill::Cooking);
        let (two, _) = staffed_cook_minute(&base, 2, 0.0, 1.0, Skill::Cooking);
        let (tired, _) = staffed_cook_minute(&base, 1, 1.0, 1.0, Skill::Cooking);
        let (hurt, _) = staffed_cook_minute(&base, 1, 0.0, 0.4, Skill::Cooking);
        let (relief, relief_activity) = staffed_cook_minute(&base, 1, 0.0, 1.0, Skill::General);
        assert!(one > 0.0, "one cook added no time");
        assert!(
            (two - one * 2.0).abs() < 1e-6,
            "two cooks {two} one cook {one}"
        );
        assert!(
            (tired - one * 0.5).abs() < 1e-6,
            "tired {tired} rested {one}"
        );
        assert!((hurt - one * 0.5).abs() < 1e-6, "hurt {hurt} rested {one}");
        assert!(
            (relief - one * 0.5).abs() < 1e-6,
            "unmatched {relief} matched {one}"
        );
        assert_eq!(activity, Activity::Cooking);
        assert_eq!(relief_activity, Activity::Cooking);
    }

    #[test]
    fn fatigue_halves_a_fishers_catch() {
        let base = World::generate(34, 1_700_000_000).expect("layout");
        let rested = fish_caught(&base, 0.0, 1.0);
        let tired = fish_caught(&base, 1.0, 1.0);
        let dead = fish_caught(&base, 0.0, 0.0);
        let absent = fish_caught_outside(&base);
        assert!(rested > 0.0, "rested fisher landed nothing");
        assert!(
            (tired - rested * 0.5).abs() < 1e-9,
            "tired {tired} rested {rested}"
        );
        assert!(dead.abs() < 1e-9, "dead fisher landed {dead}");
        assert!(absent.abs() < 1e-9, "empty fishing room landed {absent}");
    }

    #[test]
    fn memory_store_round_trip() {
        let mut world = World::generate(5, 1_700_000_000).expect("layout");
        world.step();
        let mut store = MemoryStore::default();
        store.save(&world);
        assert_eq!(store.load().as_ref(), Some(&world));
    }

    #[test]
    fn engines_burn_lng_and_cover_the_hotel_load() {
        let mut world = World::generate(41, 1_700_000_000).expect("layout");
        let fuel_before = world.total(Good::LngKg);
        world.step();
        assert!(
            world.power.supply_kwh > 10.0,
            "supply {}",
            world.power.supply_kwh
        );
        assert!(world.power.hvac_demanded > world.power.clinic_demanded);
        assert!((world.power.hvac_served - world.power.hvac_demanded).abs() < 1e-6);
        assert!(world.total(Good::LngKg) < fuel_before);
        assert!(world.support.engines.iter().any(|engine| engine.online));
        assert!(!world.support.emergency_online);
    }

    #[test]
    fn empty_lng_tanks_drop_the_ship_onto_the_emergency_bus() {
        let mut world = World::generate(42, 1_700_000_000).expect("layout");
        world.stocks.retain(|stock| stock.good != Good::LngKg);
        world.step();
        assert!(world.support.emergency_online);
        assert!(world.support.engines.iter().all(|engine| !engine.online));
        assert!((world.power.clinic_served - world.power.clinic_demanded).abs() < 1e-6);
        assert!(world.power.hydro_served + 1e-6 < world.power.hydro_demanded);
    }

    #[test]
    fn hotel_water_becomes_sewage_and_desal_water_reaches_the_store() {
        let mut world = World::generate(43, 1_700_000_000).expect("layout");
        let desal = world.first_room(RoomKind::Desalination).expect("desal");
        let store = world.first_room(RoomKind::WaterStore).expect("store");
        world.add_stock(desal, Good::WaterL, 400.0);
        let store_before = world.room_qty(store, Good::WaterL);
        let sewage_before = world.total(Good::WastewaterL);
        let living = world.crew.iter().filter(|crew| crew.health > 0.0).count();
        let hotel_l = living as f64 * crate::support::HOTEL_WATER_L_PER_PERSON_DAY / 1440.0;
        world.step();
        assert!(
            world.room_qty(store, Good::WaterL) + hotel_l > store_before,
            "store {} hotel {hotel_l} before {store_before}",
            world.room_qty(store, Good::WaterL)
        );
        assert!(world.room_qty(desal, Good::WaterL) < 400.0);
        assert!(world.total(Good::WastewaterL) > sewage_before);
    }

    #[test]
    fn renewable_food_supplements_the_weekly_tender() {
        let world = World::generate(49, 1_700_000_000).expect("layout");
        let scale = world.food_plant_scale();
        let hydro: f64 = world
            .crops
            .iter()
            .map(|crop| {
                let staffed = f64::from(world.room_duty_minutes(crop.room_id));
                crop.area_m2 * HYDRO_YIELD_KG_PER_M2 / HYDRO_CYCLE_DAYS * (staffed / 1440.0)
            })
            .sum();
        let watch_hours: f64 = world
            .crew
            .iter()
            .filter(|crew| crew.department == Department::Fishing)
            .map(|crew| f64::from(watch_duty_minutes(world.planned_watch_offset(crew))) / 60.0)
            .sum();
        assert!(
            (watch_hours - 18.0).abs() < 1e-9,
            "fishers have {watch_hours} watch-hours after Florida night"
        );
        let fish = watch_hours * FISH_KG_PER_FISHER_DAY / 24.0;
        let daily_need = POPULATION as f64 * crate::support::FOOD_FALLBACK_KG_PER_PERSON_DAY;
        const {
            assert!(
                crate::support::FOOD_FALLBACK_KG_PER_PERSON_DAY
                    > crate::support::FOOD_KG_PER_PERSON_DAY
            );
        }
        let supplement = crate::economy::supplement_kg_per_day();
        assert!(
            (hydro + fish) * scale > supplement,
            "scaled renewable food {} kg cannot cover the {supplement} kg supplement",
            (hydro + fish) * scale
        );
        assert!(
            (hydro + fish) * scale < daily_need,
            "scaled renewable food {} kg should stay a supplement beside the weekly tender",
            (hydro + fish) * scale
        );
        let meal = recipe(RecipeId::CookMeal)
            .outputs
            .iter()
            .find(|(good, _)| *good == Good::MealKg)
            .map(|(_, qty)| *qty)
            .expect("meal output");
        let scaled_meal = world
            .scaled_recipe_pairs(RecipeId::CookMeal, recipe(RecipeId::CookMeal).outputs)
            .into_iter()
            .find(|(good, _)| *good == Good::MealKg)
            .map(|(_, qty)| qty)
            .expect("scaled meal");
        assert!((scaled_meal - meal * scale).abs() < 1e-9);
        let bread = world
            .scaled_recipe_pairs(RecipeId::BakeBread, recipe(RecipeId::BakeBread).outputs)
            .into_iter()
            .find(|(good, _)| *good == Good::BreadKg)
            .map(|(_, qty)| qty)
            .expect("scaled bread");
        assert!(bread > 1.40);
        let base = World::generate(50, 1_700_000_000).expect("layout");
        let caught = fish_caught(&base, 0.0, 1.0);
        let unscaled = FISH_KG_PER_FISHER_DAY / 1440.0;
        let fish_scale = base.food_plant_scale();
        assert!(
            (caught - unscaled * fish_scale).abs() < 1e-6,
            "fisher landed {caught} kg, expected {}",
            unscaled * fish_scale
        );
    }

    #[test]
    fn compost_recycling_keeps_scaled_hydro_nutrients() {
        let start = crate::unix_at_florida_minute(2026, 12, 26, 10 * 60).expect("10:00");
        let mut world = World::generate(52, start).expect("layout");
        let scale = world.food_plant_scale();
        let compost_in = world
            .scaled_recipe_pairs(
                RecipeId::CompostNutrients,
                recipe(RecipeId::CompostNutrients).inputs,
            )
            .into_iter()
            .find(|(good, _)| *good == Good::CompostKg)
            .map(|(_, qty)| qty)
            .expect("scaled compost input");
        let nutrients_out = world
            .scaled_recipe_pairs(
                RecipeId::CompostNutrients,
                recipe(RecipeId::CompostNutrients).outputs,
            )
            .into_iter()
            .find(|(good, _)| *good == Good::NutrientKg)
            .map(|(_, qty)| qty)
            .expect("scaled nutrient output");
        assert!((compost_in - scale).abs() < 1e-9);
        assert!((nutrients_out - 0.55 * scale).abs() < 1e-9);

        let waste = world
            .first_room(RoomKind::WasteTreatment)
            .expect("waste treatment");
        let duty_hours = f64::from(world.room_duty_minutes(waste)) / 60.0;
        let batches = duty_hours / 2.0;
        let recycled = batches * compost_in;
        let hydro_compost: f64 = world
            .crops
            .iter()
            .map(|crop| {
                let staffed = f64::from(world.room_duty_minutes(crop.room_id));
                crop.area_m2 * HYDRO_YIELD_KG_PER_M2 / HYDRO_CYCLE_DAYS
                    * (staffed / 1440.0)
                    * scale
                    * 0.25
            })
            .sum();
        assert!(
            recycled + 1e-9 >= hydro_compost,
            "composting {recycled} kg cannot recycle {hydro_compost} kg of hydro compost"
        );

        let station = world
            .stations
            .iter()
            .find(|station| station.recipe == Some(RecipeId::CompostNutrients))
            .cloned()
            .expect("compost station");
        let worker = world
            .crew
            .iter()
            .position(|crew| crew.station_id == Some(station.id))
            .expect("waste worker");
        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        world.crew[worker].watch_offset_min = on_shift_offset(minute);
        world.crew[worker].health = 1.0;
        world.crew[worker].fatigue = 0.0;
        world.crew[worker].hunger = 0.0;
        world.crew[worker].thirst = 0.0;
        place(&mut world, worker, station.room_id);
        world
            .stocks
            .retain(|stock| stock.good != Good::CompostKg && stock.good != Good::NutrientKg);
        let job_id = world.next_job_id;
        world.next_job_id += 1;
        world.jobs.push(Job {
            id: job_id,
            station_id: station.id,
            recipe: RecipeId::CompostNutrients,
            elapsed_seconds: recipe(RecipeId::CompostNutrients).duration_seconds - 1.0,
        });
        world.step();
        assert!(
            (world.total(Good::NutrientKg) - nutrients_out).abs() < 1e-6,
            "scaled compost left {} kg nutrients, expected {nutrients_out}",
            world.total(Good::NutrientKg)
        );
        assert!(world.total(Good::CompostKg) < 1e-6);
    }

    #[test]
    fn hydro_harvest_reaches_the_cold_store_and_can_be_eaten() {
        let start = crate::unix_at_florida_minute(2026, 12, 26, 10 * 60).expect("10:00");
        let mut world = World::generate(53, start).expect("layout");
        let crop = world.crops[0].clone();
        let farmer = world
            .crew
            .iter()
            .position(|crew| {
                crew.department == Department::Hydroponics
                    && crew.station_id.is_some_and(|station_id| {
                        world.stations[station_id as usize].room_id == crop.room_id
                    })
            })
            .expect("hydro farmer");
        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        world.crew[farmer].watch_offset_min = on_watch(minute);
        world.crew[farmer].health = 1.0;
        world.crew[farmer].fatigue = 0.0;
        place(&mut world, farmer, crop.room_id);
        world.crops[0].progress_days = HYDRO_CYCLE_DAYS;
        let cold = world.first_room(RoomKind::ColdStore).expect("cold store");
        let hydro_before = qty_in(&world, crop.room_id, Good::VegetablesKg);
        let cold_before = qty_in(&world, cold, Good::VegetablesKg);
        let expected = crop.area_m2 * HYDRO_YIELD_KG_PER_M2 * world.food_plant_scale();
        world.tick_hydro(minute, 1.0);
        assert!(
            (qty_in(&world, crop.room_id, Good::VegetablesKg) - hydro_before).abs() < 1e-9,
            "harvest stayed in the hydroponics room"
        );
        assert!(
            (qty_in(&world, cold, Good::VegetablesKg) - (cold_before + expected)).abs() < 1e-6,
            "cold store vegetables {} expected {}",
            qty_in(&world, cold, Good::VegetablesKg),
            cold_before + expected
        );

        let mess = world.first_room(RoomKind::Mess).expect("mess");
        world.stocks.retain(|stock| {
            stock.good != Good::MealKg
                && stock.good != Good::BreadKg
                && stock.good != Good::FishKg
                && (stock.good != Good::VegetablesKg || stock.room_id == cold)
        });
        for crew in &mut world.crew {
            crew.hunger = 0.2;
            crew.thirst = 0.2;
            crew.health = 1.0;
        }
        world.crew[0].hunger = 0.95;
        only_one_in(&mut world, 0, mess);
        let vegetables_before = qty_in(&world, cold, Good::VegetablesKg);
        world.step();
        assert!(world.crew[0].hunger < 0.95);
        assert!(
            (qty_in(&world, cold, Good::VegetablesKg) - (vegetables_before - STORED_BITE_KG)).abs()
                < 1e-9
        );
    }

    #[test]
    fn hop_cache_does_not_keep_a_vector_for_every_room() {
        let world = World::generate(51, 1_700_000_000).expect("layout");
        assert!(world.rooms.len() > HOP_CACHE_LIMIT);
        let adj = adjacency(&world.doors, world.rooms.len());
        let mut hops = HopCache::new(world.rooms.len());
        for room_id in 0..world.rooms.len() as u32 {
            let distances = hops.distances(&adj, room_id);
            assert_eq!(distances.len(), world.rooms.len());
            assert!(hops.cached() <= HOP_CACHE_LIMIT);
        }
        assert_eq!(hops.cached(), HOP_CACHE_LIMIT);
        assert!(hops.cached() < world.rooms.len());
    }

    #[test]
    fn florida_night_keeps_an_on_shift_engineer_from_repairing() {
        let start = crate::unix_at_florida_minute(2026, 12, 26, 23 * 60).expect("23:00");
        let mut world = World::generate(47, start).expect("layout");
        let room_id = world.support.engines[0].room_id;
        world.support.engines[0].tripped = true;
        world.support.engines[0].online = false;
        world.support.engines[0].repair_minutes = 0;
        let engineer = world
            .crew
            .iter()
            .position(|crew| {
                crew.department == Department::Engineering && crew.station_id.is_some()
            })
            .expect("engineer");
        for _ in 0..ENGINE_REPAIR_MINUTES {
            let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
            assert!(crate::is_florida_night(world.last_tick_unix + STEP_SECONDS));
            world.crew[engineer].watch_offset_min = on_watch(minute);
            world.crew[engineer].health = 1.0;
            place(&mut world, engineer, room_id);
            world.support.engines[0].tripped = true;
            world.step();
        }
        assert!(world.support.engines[0].tripped);
        assert_eq!(world.support.engines[0].repair_minutes, 0);
    }

    #[test]
    fn a_crowded_room_still_fills_a_free_stand_spot() {
        let mut world = World::generate(48, 1_700_000_000).expect("layout");
        let mess = world
            .rooms
            .iter()
            .find(|room| room.kind == RoomKind::Mess)
            .expect("mess")
            .clone();
        let doorway = doorway_midpoint(&world, mess.id);
        let spots = stand_spots(mess.kind, &mess.polygon, doorway);
        assert!(spots.points.len() >= 2);
        let crowd = spots.points.len() + 3;
        let social = world.social_rooms();
        let guests: Vec<usize> = world
            .crew
            .iter()
            .enumerate()
            .filter(|(_, crew)| {
                crew.station_id.is_none()
                    && world.social_room_for(crew.id, &social) == Some(mess.id)
            })
            .map(|(index, _)| index)
            .take(crowd)
            .collect();
        assert_eq!(guests.len(), crowd, "not enough passengers for this mess");
        let (cx, cy) = polygon_centroid(&mess.polygon);
        for &index in &guests {
            world.crew[index].hunger = 0.1;
            world.crew[index].thirst = 0.1;
            world.crew[index].fatigue = 0.0;
            world.crew[index].companionship = 0.0;
            world.crew[index].health = 1.0;
            world.crew[index].room_id = mess.id;
            world.crew[index].deck = mess.deck;
            world.crew[index].x = cx;
            world.crew[index].y = cy;
        }
        world.step();
        let mut filled = 0usize;
        for spot in &spots.points {
            let taken = guests.iter().any(|&index| {
                world.crew[index].room_id == mess.id
                    && same_point((world.crew[index].x, world.crew[index].y), *spot)
            });
            if taken {
                filled += 1;
            }
        }
        assert_eq!(
            filled,
            spots.points.len(),
            "crowded mess left {} of {} stand spots empty",
            spots.points.len() - filled,
            spots.points.len()
        );
    }

    #[test]
    fn a_crowded_daytime_stroll_does_not_snap_back() {
        let start = crate::unix_at_florida_minute(2026, 12, 27, 10 * 60).expect("10:00");
        let mut world = World::generate(48, start).expect("layout");
        assert!(!crate::is_florida_night(
            world.last_tick_unix + STEP_SECONDS
        ));
        let mess = world
            .rooms
            .iter()
            .find(|room| room.kind == RoomKind::Mess)
            .expect("mess")
            .clone();
        let doorway = doorway_midpoint(&world, mess.id);
        let spots = stand_spots(mess.kind, &mess.polygon, doorway);
        assert!(spots.points.len() >= 2);
        let social = world.social_rooms();
        let guests: Vec<usize> = world
            .crew
            .iter()
            .enumerate()
            .filter(|(_, crew)| {
                crew.station_id.is_none()
                    && world.social_room_for(crew.id, &social) == Some(mess.id)
            })
            .map(|(index, _)| index)
            .take(spots.points.len())
            .collect();
        assert_eq!(
            guests.len(),
            spots.points.len(),
            "not enough passengers to fill this mess"
        );
        for (guest, spot) in guests.iter().copied().zip(spots.points.iter().copied()) {
            let crew = &mut world.crew[guest];
            crew.hunger = 0.1;
            crew.thirst = 0.1;
            crew.fatigue = 0.0;
            crew.companionship = 0.0;
            crew.health = 1.0;
            crew.room_id = mess.id;
            crew.deck = mess.deck;
            crew.x = spot.0;
            crew.y = spot.1;
        }
        let before: Vec<(f32, f32)> = guests
            .iter()
            .map(|&index| (world.crew[index].x, world.crew[index].y))
            .collect();
        world.step();
        assert!(!crate::is_florida_night(world.last_tick_unix));
        let stayed = guests
            .iter()
            .zip(before)
            .filter(|&(&index, (x, y))| {
                world.crew[index].room_id == mess.id
                    && same_point((world.crew[index].x, world.crew[index].y), (x, y))
            })
            .count();
        assert!(
            stayed < guests.len() / 2,
            "{stayed} of {} crowded diners stayed on the stand spot they started from",
            guests.len()
        );
        assert_living_in_room_do_not_share(&world, mess.id);
    }

    #[test]
    fn a_crowded_stroll_does_not_leave_living_diners_sharing_a_stand_spot() {
        let start = crate::unix_at_florida_minute(2026, 12, 27, 10 * 60).expect("10:00");
        let mut world = World::generate(48, start).expect("layout");
        let mess = world
            .rooms
            .iter()
            .find(|room| room.kind == RoomKind::Mess)
            .expect("mess")
            .clone();
        let doorway = doorway_midpoint(&world, mess.id);
        let spots = stand_spots(mess.kind, &mess.polygon, doorway);
        assert!(spots.points.len() >= 2);
        let social = world.social_rooms();
        let guests: Vec<usize> = world
            .crew
            .iter()
            .enumerate()
            .filter(|(_, crew)| {
                crew.station_id.is_none()
                    && world.social_room_for(crew.id, &social) == Some(mess.id)
            })
            .map(|(index, _)| index)
            .take(spots.points.len() + 1)
            .collect();
        assert_eq!(
            guests.len(),
            spots.points.len() + 1,
            "not enough passengers to stack this mess"
        );
        for (guest, spot) in guests
            .iter()
            .copied()
            .take(spots.points.len())
            .zip(spots.points.iter().copied())
        {
            let crew = &mut world.crew[guest];
            crew.hunger = 0.1;
            crew.thirst = 0.1;
            crew.fatigue = 0.0;
            crew.companionship = 0.0;
            crew.health = 1.0;
            crew.room_id = mess.id;
            crew.deck = mess.deck;
            crew.x = spot.0;
            crew.y = spot.1;
        }
        let walker = guests[0];
        let stacked = guests[spots.points.len()];
        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        let movers = MoveCache::new(&world);
        let current = (world.crew[walker].x, world.crew[walker].y);
        let dest = next_stroll_spot(
            &spots.points,
            current,
            world.crew[walker].id,
            minute,
            |spot| movers.taken_by_other(mess.id, walker, spot),
        )
        .expect("stroll destination");
        let stacked_crew = &mut world.crew[stacked];
        stacked_crew.hunger = 0.1;
        stacked_crew.thirst = 0.1;
        stacked_crew.fatigue = 0.0;
        stacked_crew.companionship = 0.0;
        stacked_crew.health = 1.0;
        stacked_crew.room_id = mess.id;
        stacked_crew.deck = mess.deck;
        stacked_crew.x = dest.0;
        stacked_crew.y = dest.1;
        let mut movers = MoveCache::new(&world);
        world.stroll_in_room(walker, minute, &mut movers);
        let walker_point = (world.crew[walker].x, world.crew[walker].y);
        assert!(
            !same_point(walker_point, current),
            "stroll snapped back to the origin spot"
        );
        let sharing = guests.iter().copied().any(|index| {
            index != walker
                && is_alive(&world.crew[index])
                && world.crew[index].room_id == mess.id
                && same_point((world.crew[index].x, world.crew[index].y), walker_point)
        });
        assert!(
            !sharing,
            "walker shared stand spot {walker_point:?} with another living diner"
        );
    }

    #[test]
    fn a_daytime_stroll_does_not_move_dead_crew() {
        let start = crate::unix_at_florida_minute(2026, 12, 27, 10 * 60).expect("10:00");
        let mut world = World::generate(48, start).expect("layout");
        let mess = world
            .rooms
            .iter()
            .find(|room| room.kind == RoomKind::Mess)
            .expect("mess")
            .clone();
        let doorway = doorway_midpoint(&world, mess.id);
        let spots = stand_spots(mess.kind, &mess.polygon, doorway);
        assert!(spots.points.len() >= 2);
        let social = world.social_rooms();
        let guests: Vec<usize> = world
            .crew
            .iter()
            .enumerate()
            .filter(|(_, crew)| {
                crew.station_id.is_none()
                    && world.social_room_for(crew.id, &social) == Some(mess.id)
            })
            .map(|(index, _)| index)
            .take(spots.points.len())
            .collect();
        assert_eq!(
            guests.len(),
            spots.points.len(),
            "not enough passengers to fill this mess"
        );
        for (guest, spot) in guests.iter().copied().zip(spots.points.iter().copied()) {
            let crew = &mut world.crew[guest];
            crew.hunger = 0.1;
            crew.thirst = 0.1;
            crew.fatigue = 0.0;
            crew.companionship = 0.0;
            crew.health = 1.0;
            crew.room_id = mess.id;
            crew.deck = mess.deck;
            crew.x = spot.0;
            crew.y = spot.1;
        }
        let walker = guests[0];
        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        let movers = MoveCache::new(&world);
        let current = (world.crew[walker].x, world.crew[walker].y);
        let dest = next_stroll_spot(
            &spots.points,
            current,
            world.crew[walker].id,
            minute,
            |spot| movers.taken_by_other(mess.id, walker, spot),
        )
        .expect("stroll destination");
        let dead = guests
            .iter()
            .copied()
            .find(|&index| {
                index != walker && same_point((world.crew[index].x, world.crew[index].y), dest)
            })
            .expect("diner on stroll destination");
        world.crew[dead].health = 0.0;
        let dead_room = world.crew[dead].room_id;
        let dead_x = world.crew[dead].x;
        let dead_y = world.crew[dead].y;
        let mut movers = MoveCache::new(&world);
        world.stroll_in_room(walker, minute, &mut movers);
        assert!(
            !same_point((world.crew[walker].x, world.crew[walker].y), current),
            "stroll snapped back to the origin spot"
        );
        assert_eq!(world.crew[dead].health, 0.0);
        assert_eq!(world.crew[dead].room_id, dead_room);
        assert_eq!(world.crew[dead].x, dead_x);
        assert_eq!(world.crew[dead].y, dead_y);
    }

    #[test]
    fn short_irrigation_leaves_the_water_and_the_later_crop() {
        let mut world = World::generate(45, 1_700_000_000).expect("layout");
        assert!(world.crops.len() >= 2);
        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        for crop in world.crops.clone() {
            let farmer = world
                .crew
                .iter()
                .position(|crew| {
                    crew.department == Department::Hydroponics
                        && crew.station_id.is_some_and(|station_id| {
                            world.stations[station_id as usize].room_id == crop.room_id
                        })
                })
                .expect("hydro farmer");
            world.crew[farmer].watch_offset_min = on_watch(minute);
            world.crew[farmer].health = 1.0;
            place(&mut world, farmer, crop.room_id);
        }
        let smallest = world
            .crops
            .iter()
            .map(|crop| irrigation_l(crop.area_m2))
            .fold(f64::MAX, f64::min);
        world.stocks.retain(|stock| stock.good != Good::WaterL);
        let store = world.first_room(RoomKind::WaterStore).expect("store");
        let short = smallest * 0.4;
        world.add_stock(store, Good::WaterL, short);
        let progress: Vec<f64> = world.crops.iter().map(|crop| crop.progress_days).collect();
        world.tick_hydro(minute, 1.0);
        assert!((world.total(Good::WaterL) - short).abs() < 1e-9);
        assert_eq!(
            world
                .crops
                .iter()
                .map(|crop| crop.progress_days)
                .collect::<Vec<_>>(),
            progress
        );
    }

    #[test]
    fn crew_steps_through_a_head_door_and_not_through_a_wall() {
        let mut world = World::generate(7, 1_700_000_000).expect("layout");
        let head_id = world.first_room(RoomKind::Head).expect("head");
        let head = world.rooms[head_id as usize].clone();
        let corridor = corridor_neighbor(&world, head.id).expect("head on a corridor");
        let span = shared_edge_span(&corridor.polygon, &head.polygon).expect("door span");
        let door = span.midpoint();
        let (hx, hy) = polygon_centroid(&head.polygon);
        let start = beyond(door, [hx, hy], 1.5);
        assert!(
            room_contains(&corridor, start[0], start[1]),
            "approach point should sit in the corridor"
        );

        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        world.crew[0].watch_offset_min = off_watch(minute);
        world.crew[0].hunger = 0.0;
        world.crew[0].thirst = 0.0;
        world.crew[0].health = 1.0;
        world.crew[0].fatigue = 0.9;
        world.crew[0].room_id = corridor.id;
        world.crew[0].deck = corridor.deck;
        world.crew[0].x = start[0];
        world.crew[0].y = start[1];
        world.step();

        let arrived = &world.crew[0];
        assert_eq!(arrived.room_id, head.id);
        assert!(room_contains(&head, arrived.x, arrived.y));
        assert!(segment_crosses_span(start, [arrived.x, arrived.y], span));

        let blocked_ids: Vec<u32> = world
            .rooms
            .iter()
            .filter(|room| {
                room.deck == corridor.deck && room.id != corridor.id && room.id != head.id
            })
            .map(|room| room.id)
            .collect();
        let blocked = blocked_ids
            .into_iter()
            .find_map(|id| {
                if door_between(&world, corridor.id, id) {
                    None
                } else {
                    world.rooms.iter().find(|room| room.id == id).cloned()
                }
            })
            .expect("room that does not share the corridor door");
        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        world.crew[0].watch_offset_min = off_watch(minute);
        world.crew[0].hunger = 0.0;
        world.crew[0].thirst = 0.0;
        world.crew[0].health = 1.0;
        world.crew[0].fatigue = 0.9;
        world.crew[0].room_id = corridor.id;
        world.crew[0].deck = corridor.deck;
        world.crew[0].x = start[0];
        world.crew[0].y = start[1];
        world.step();
        assert_ne!(world.crew[0].room_id, blocked.id);
        if world.crew[0].room_id != corridor.id {
            let arrived_id = world.crew[0].room_id;
            assert!(
                door_between(&world, corridor.id, arrived_id),
                "a step leaves only through a door"
            );
        }
    }

    #[test]
    fn every_berth_has_a_bed_and_every_head_has_a_toilet_and_shower() {
        let world = World::generate(8, 1_700_000_000).expect("layout");
        let mut berths = 0;
        let mut heads = 0;
        for index in 0..world.rooms.len() {
            let room = world.rooms[index].clone();
            let doorway = door_midpoint(&world, room.id);
            let fittings = cabin_fittings(room.kind, &room.polygon, doorway);
            match room.kind {
                RoomKind::Berth => {
                    berths += 1;
                    assert!(doorway.is_some(), "{} has no door", room.name);
                    assert_eq!(
                        fittings
                            .iter()
                            .filter(|fitting| fitting.kind == FittingKind::Bed)
                            .count(),
                        1,
                        "{}",
                        room.name
                    );
                }
                RoomKind::Infirmary => {
                    assert!(doorway.is_some(), "{} has no door", room.name);
                    assert_eq!(
                        fittings
                            .iter()
                            .filter(|fitting| fitting.kind == FittingKind::Bed)
                            .count(),
                        crate::BEDS_PER_WARD,
                        "{}",
                        room.name
                    );
                }
                RoomKind::Head => {
                    heads += 1;
                    assert!(doorway.is_some(), "{} has no door", room.name);
                    assert!(
                        fittings
                            .iter()
                            .any(|fitting| fitting.kind == FittingKind::Toilet),
                        "{}",
                        room.name
                    );
                    assert!(
                        fittings
                            .iter()
                            .any(|fitting| fitting.kind == FittingKind::Shower),
                        "{}",
                        room.name
                    );
                    let toilet = fittings
                        .iter()
                        .find(|fitting| fitting.kind == FittingKind::Toilet)
                        .unwrap();
                    let shower = fittings
                        .iter()
                        .find(|fitting| fitting.kind == FittingKind::Shower)
                        .unwrap();
                    let dx = toilet.center[0] - shower.center[0];
                    let dy = toilet.center[1] - shower.center[1];
                    assert!(dx * dx + dy * dy > 1.0, "toilet and shower share a spot");
                }
                RoomKind::Corridor
                | RoomKind::Stair
                | RoomKind::Hydroponics
                | RoomKind::Fishing
                | RoomKind::ColdStore
                | RoomKind::DryStore
                | RoomKind::Galley
                | RoomKind::Bakery
                | RoomKind::Restaurant
                | RoomKind::Mess
                | RoomKind::Desalination
                | RoomKind::WaterStore
                | RoomKind::WasteTreatment
                | RoomKind::Recycling
                | RoomKind::Carpentry
                | RoomKind::Sewing
                | RoomKind::Metalwork
                | RoomKind::Laundry
                | RoomKind::TimberStore
                | RoomKind::MetalStore
                | RoomKind::Clinic
                | RoomKind::Emergency
                | RoomKind::OperatingTheatre
                | RoomKind::Pathology
                | RoomKind::Radiography
                | RoomKind::Engineering
                | RoomKind::Electrical
                | RoomKind::FuelStore
                | RoomKind::Bridge => assert!(fittings.is_empty(), "{}", room.name),
            }
            for fitting in fittings {
                assert!(
                    fitting_inside_room(&room.polygon, fitting),
                    "{:?} in {} sits outside the room",
                    fitting.kind,
                    room.name
                );
            }
        }
        assert!(berths > 0);
        assert!(heads > 0);
    }

    #[test]
    fn two_crew_in_one_room_do_not_share_a_point() {
        let mut world = World::generate(2, 1_700_000_000).expect("layout");
        assert_roommates_do_not_share(&world);

        let mess = world
            .rooms
            .iter()
            .find(|room| room.kind == RoomKind::Mess)
            .expect("mess")
            .clone();
        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        let (mx, my) = polygon_centroid(&mess.polygon);
        for index in [0, 1] {
            let crew = &mut world.crew[index];
            crew.watch_offset_min = off_shift_offset(minute);
            crew.hunger = 1.2;
            crew.thirst = 0.0;
            crew.fatigue = 0.0;
            crew.health = 1.0;
            crew.room_id = mess.id;
            crew.deck = mess.deck;
            crew.x = mx;
            crew.y = my;
        }
        world.step();
        assert_eq!(world.crew[0].room_id, mess.id);
        assert_eq!(world.crew[1].room_id, mess.id);
        assert!(!same_point(
            (world.crew[0].x, world.crew[0].y),
            (world.crew[1].x, world.crew[1].y)
        ));
        assert!(room_contains(&mess, world.crew[0].x, world.crew[0].y));
        assert!(room_contains(&mess, world.crew[1].x, world.crew[1].y));

        let berth = world
            .rooms
            .iter()
            .find(|room| room.kind == RoomKind::Berth)
            .expect("berth")
            .clone();
        for crew in &mut world.crew {
            if crew.room_id == berth.id {
                crew.room_id = mess.id;
            }
        }
        let (bx, by) = polygon_centroid(&berth.polygon);
        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        let station_id = world.stations.len() as u32;
        world.stations.push(Station {
            id: station_id,
            room_id: berth.id,
            recipe: None,
        });
        for index in [0, 1] {
            let crew = &mut world.crew[index];
            crew.watch_offset_min = on_shift_offset(minute);
            crew.hunger = 0.1;
            crew.thirst = 0.0;
            crew.fatigue = 0.0;
            crew.health = 1.0;
            crew.companionship = 0.0;
            crew.berth_id = berth.id;
            crew.station_id = Some(station_id);
            crew.room_id = berth.id;
            crew.deck = berth.deck;
            crew.x = bx;
            crew.y = by;
        }
        world.step();
        assert_eq!(world.crew[0].room_id, berth.id);
        assert_eq!(world.crew[1].room_id, berth.id);
        assert!(!same_point(
            (world.crew[0].x, world.crew[0].y),
            (world.crew[1].x, world.crew[1].y)
        ));
        assert!(room_contains(&berth, world.crew[0].x, world.crew[0].y));
        assert!(room_contains(&berth, world.crew[1].x, world.crew[1].y));
        let doorway = doorway_midpoint(&world, berth.id);
        let bed = stand_spots(RoomKind::Berth, &berth.polygon, doorway).points[0];
        let on_bed = same_point((world.crew[0].x, world.crew[0].y), bed)
            || same_point((world.crew[1].x, world.crew[1].y), bed);
        assert!(on_bed, "a berth mate should take the free bed");
        if !same_point(bed, (bx, by)) {
            let sleeper = if same_point((world.crew[0].x, world.crew[0].y), bed) {
                (world.crew[0].x, world.crew[0].y)
            } else {
                (world.crew[1].x, world.crew[1].y)
            };
            assert!(!same_point(sleeper, (bx, by)));
        }
    }

    #[test]
    fn low_health_walks_less_far() {
        let mut world = World::generate(3, 1_700_000_000).expect("layout");
        let (healthy, hurt) = walked_distances(&mut world, 1.0, 0.4, 0.0, 0.0);
        assert!(
            hurt < healthy,
            "hurt {hurt} should cover less ground than healthy {healthy}"
        );
    }

    #[test]
    fn full_fatigue_walks_less_far() {
        let mut world = World::generate(3, 1_700_000_000).expect("layout");
        let (rested, tired) = walked_distances(&mut world, 1.0, 1.0, 0.0, 1.0);
        assert!(
            tired < rested,
            "tired {tired} should cover less ground than rested {rested}"
        );
    }

    #[test]
    fn fatigue_one_still_walks_and_health_zero_stays_still() {
        let mut world = World::generate(3, 1_700_000_000).expect("layout");
        let (dead, tired) = walked_distances(&mut world, 0.0, 1.0, 1.0, 1.0);
        let full = WALK_METRES_PER_SECOND * (STEP_SECONDS as f32);
        let expected = full * 0.2;
        assert!(
            (tired - expected).abs() < 0.05,
            "fatigue 1 covered {tired}, expected about {expected:.1}"
        );
        assert!(dead < 0.01, "health 0 covered {dead}");
    }

    #[test]
    fn walks_to_the_nearer_mess() {
        let mut world = World::generate(9, 1_700_000_000).expect("layout");
        let lowest = world.first_room(RoomKind::Mess).expect("mess");
        let adj = adjacency(&world.doors, world.rooms.len());
        let mut choice = None;
        for room in &world.rooms {
            if matches!(
                room.kind,
                RoomKind::Mess | RoomKind::Restaurant | RoomKind::Galley
            ) {
                continue;
            }
            let Some(mess_id) = world.nearest_room(&adj, room.id, RoomKind::Mess) else {
                continue;
            };
            if mess_id == lowest {
                continue;
            }
            let Some(next) = next_hop(&adj, room.id, mess_id) else {
                continue;
            };
            let Some(target) = world.rooms.get(next as usize) else {
                continue;
            };
            let Some(span) = shared_edge_span(&room.polygon, &target.polygon) else {
                continue;
            };
            let door = span.midpoint();
            let inside = polygon_centroid(&target.polygon);
            let start = beyond(door, [inside.0, inside.1], 1.2);
            if !room_contains(room, start[0], start[1]) {
                continue;
            }
            choice = Some((room.id, room.deck, mess_id, next, start));
            break;
        }
        let (room_id, deck, mess_id, next, start) =
            choice.expect("a nearer mess than the lowest id");
        world.stocks.retain(|stock| stock.good != Good::MealKg);
        world.add_stock(mess_id, Good::MealKg, 1.0);
        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        let crew = &mut world.crew[0];
        crew.watch_offset_min = off_shift_offset(minute);
        crew.hunger = 0.95;
        crew.thirst = 0.0;
        crew.fatigue = 0.0;
        crew.health = 1.0;
        crew.room_id = room_id;
        crew.deck = deck;
        crew.x = start[0];
        crew.y = start[1];
        world.step();
        assert_ne!(mess_id, lowest);
        assert_eq!(world.crew[0].room_id, next);
    }

    fn assert_living_in_room_do_not_share(world: &World, room_id: u32) {
        for left in 0..world.crew.len() {
            for right in (left + 1)..world.crew.len() {
                let a = &world.crew[left];
                let b = &world.crew[right];
                if a.health <= 0.0
                    || b.health <= 0.0
                    || a.room_id != room_id
                    || b.room_id != room_id
                {
                    continue;
                }
                assert!(
                    !same_point((a.x, a.y), (b.x, b.y)),
                    "{} and {} share a point in room {}",
                    a.name,
                    b.name,
                    a.room_id
                );
            }
        }
    }

    fn assert_roommates_do_not_share(world: &World) {
        for left in 0..world.crew.len() {
            for right in (left + 1)..world.crew.len() {
                let a = &world.crew[left];
                let b = &world.crew[right];
                if a.health <= 0.0 || b.health <= 0.0 || a.room_id != b.room_id {
                    continue;
                }
                assert!(
                    !same_point((a.x, a.y), (b.x, b.y)),
                    "{} and {} share a point in room {}",
                    a.name,
                    b.name,
                    a.room_id
                );
            }
        }
    }

    /// Place a healthy and a slowed walker on one long straight approach.
    /// Returns the distance each one covered.
    fn walked_distances(
        world: &mut World,
        left_health: f64,
        right_health: f64,
        left_fatigue: f64,
        right_fatigue: f64,
    ) -> (f32, f32) {
        let (room_id, deck, start, clinic) = long_walk_toward_clinic(world);
        let station_id = world
            .stations
            .iter()
            .find(|station| station.room_id == clinic)
            .map(|station| station.id)
            .expect("clinic station");
        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        let offset = on_shift_offset(minute);
        for index in [0, 1] {
            let crew = &mut world.crew[index];
            crew.watch_offset_min = offset;
            crew.hunger = 0.0;
            crew.thirst = 0.0;
            crew.fatigue = 0.0;
            crew.health = 1.0;
            crew.room_id = room_id;
            crew.deck = deck;
            crew.x = start[0];
            crew.y = start[1];
            crew.station_id = Some(station_id);
        }
        world.crew[0].health = left_health;
        world.crew[1].health = right_health;
        world.crew[0].fatigue = left_fatigue;
        world.crew[1].fatigue = right_fatigue;
        world.step();
        assert_eq!(world.crew[0].room_id, room_id);
        assert_eq!(world.crew[1].room_id, room_id);
        let left = (world.crew[0].x - start[0]).hypot(world.crew[0].y - start[1]);
        let right = (world.crew[1].x - start[0]).hypot(world.crew[1].y - start[1]);
        (left, right)
    }

    fn long_walk_toward_clinic(world: &World) -> (u32, u8, [f32; 2], u32) {
        let adj = adjacency(&world.doors, world.rooms.len());
        let limit = WALK_METRES_PER_SECOND * (STEP_SECONDS as f32) + 5.0;
        for room in &world.rooms {
            let Some(clinic) = world.nearest_room(&adj, room.id, RoomKind::Clinic) else {
                continue;
            };
            if clinic == room.id {
                continue;
            }
            let Some(next) = next_hop(&adj, room.id, clinic) else {
                continue;
            };
            let Some(target) = world.rooms.get(next as usize) else {
                continue;
            };
            let Some(door) =
                shared_edge_span(&room.polygon, &target.polygon).map(|span| span.midpoint())
            else {
                continue;
            };
            for point in interior_samples(&room.polygon) {
                if !room_contains(room, point[0], point[1]) {
                    continue;
                }
                let reach = (point[0] - door[0]).hypot(point[1] - door[1]);
                if reach > limit {
                    return (room.id, room.deck, point, clinic);
                }
            }
        }
        panic!("no straight walk longer than one healthy step");
    }

    fn interior_samples(polygon: &[[f32; 2]]) -> Vec<[f32; 2]> {
        let mut x0 = f32::MAX;
        let mut y0 = f32::MAX;
        let mut x1 = f32::MIN;
        let mut y1 = f32::MIN;
        for point in polygon {
            x0 = x0.min(point[0]);
            y0 = y0.min(point[1]);
            x1 = x1.max(point[0]);
            y1 = y1.max(point[1]);
        }
        const INSET: f32 = 0.6;
        let (cx, cy) = polygon_centroid(polygon);
        vec![
            [x0 + INSET, y0 + INSET],
            [x1 - INSET, y0 + INSET],
            [x0 + INSET, y1 - INSET],
            [x1 - INSET, y1 - INSET],
            [cx, cy],
        ]
    }

    fn on_shift_offset(minute: u32) -> u32 {
        (1440 - (minute % 1440)) % 1440
    }

    fn cook_station(world: &World) -> Station {
        world
            .stations
            .iter()
            .find(|station| {
                station.recipe == Some(RecipeId::CookMeal)
                    && world
                        .rooms
                        .get(station.room_id as usize)
                        .is_some_and(|room| room.kind == RoomKind::Galley)
            })
            .expect("galley")
            .clone()
    }

    fn staffed_cook_minute(
        base: &World,
        cooks: usize,
        fatigue: f64,
        health: f64,
        skill: Skill,
    ) -> (f64, Activity) {
        let mut world = base.clone();
        let station = cook_station(&world);
        let chosen: Vec<usize> = world
            .crew
            .iter()
            .enumerate()
            .filter(|(_, crew)| crew.skill == Skill::Cooking)
            .map(|(index, _)| index)
            .take(cooks)
            .collect();
        assert_eq!(chosen.len(), cooks);
        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        let offset = on_shift_offset(minute);
        for &index in &chosen {
            let crew = &mut world.crew[index];
            crew.station_id = Some(station.id);
            crew.watch_offset_min = offset;
            crew.fatigue = fatigue;
            crew.health = health;
            crew.hunger = 0.0;
            crew.thirst = 0.0;
            crew.skill = skill;
        }
        for &index in &chosen {
            place(&mut world, index, station.room_id);
        }
        world.step();
        let elapsed = world
            .jobs
            .iter()
            .find(|job| job.station_id == station.id)
            .map(|job| job.elapsed_seconds)
            .expect("cook job");
        (elapsed, world.crew[chosen[0]].activity)
    }

    fn fish_caught(base: &World, fatigue: f64, health: f64) -> f64 {
        let mut world = base.clone();
        let room_id = world.first_room(RoomKind::Fishing).expect("fishing");
        let fisher = world
            .crew
            .iter()
            .position(|crew| crew.skill == Skill::Fishing)
            .expect("fisher");
        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        let station_id = world
            .stations
            .iter()
            .find(|station| station.room_id == room_id)
            .expect("fishing station")
            .id;
        world.crew[fisher].station_id = Some(station_id);
        world.crew[fisher].watch_offset_min = on_shift_offset(minute);
        world.crew[fisher].fatigue = fatigue;
        world.crew[fisher].health = health;
        world.crew[fisher].hunger = 0.0;
        world.crew[fisher].thirst = 0.0;
        place(&mut world, fisher, room_id);
        let before = world.total(Good::FishKg);
        world.step();
        world.total(Good::FishKg) - before
    }

    fn fish_caught_outside(base: &World) -> f64 {
        let mut world = base.clone();
        let before = world.total(Good::FishKg);
        world.step();
        world.total(Good::FishKg) - before
    }

    fn off_shift_offset(minute: u32) -> u32 {
        (480 + 1440 - (minute % 1440)) % 1440
    }

    #[test]
    fn a_lonely_rested_person_joins_an_occupied_mess() {
        let mut world = World::generate(21, 1_700_000_000).expect("layout");
        let messes: Vec<u32> = world
            .rooms
            .iter()
            .filter(|room| room.kind == RoomKind::Mess)
            .map(|room| room.id)
            .collect();
        assert!(messes.len() >= 2, "need two messes");
        let empty = messes[0];
        let occupied = messes[1];
        let berth = world.crew[0].berth_id;
        let park = world.first_room(RoomKind::Corridor).expect("corridor");
        for index in 0..world.crew.len() {
            place(&mut world, index, park);
        }
        place(&mut world, 0, berth);
        place(&mut world, 3, berth);
        place(&mut world, 1, occupied);
        place(&mut world, 4, occupied);
        place(&mut world, 5, empty);
        world.crew[5].health = 0.0;
        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        let off_watch = (480 + 1440 - minute % 1440) % 1440;
        world.crew[0].watch_offset_min = off_watch;
        world.crew[0].hunger = 0.2;
        world.crew[0].thirst = 0.2;
        world.crew[0].fatigue = 0.1;
        world.crew[0].health = 1.0;
        world.crew[0].companionship = 0.6;
        world.crew[3].health = 0.0;
        world.crew[3].hunger = 0.0;
        world.crew[3].thirst = 0.0;
        world.crew[3].companionship = 0.4;
        world.crew[1].health = 1.0;
        world.crew[1].hunger = 0.2;
        world.crew[1].companionship = 0.5;
        world.crew[4].health = 1.0;
        world.crew[4].hunger = 0.2;
        world.crew[4].companionship = 0.5;

        let social = world.mess_or_restaurant().expect("social room");
        assert_ne!(social, occupied);
        assert_eq!(goal_of(&world, &world.crew[0], minute), social);
        world.crew[0].companionship = 0.9;
        world.crew[0].fatigue = 0.9;
        let head = world.first_room(RoomKind::Head).expect("head");
        assert_eq!(goal_of(&world, &world.crew[0], minute), head);
        world.crew[0].fatigue = 0.1;
        assert_eq!(goal_of(&world, &world.crew[0], minute), occupied);
        assert_ne!(goal_of(&world, &world.crew[0], minute), empty);

        world.step();
        assert_eq!(world.crew[0].activity, Activity::Walking);
        assert_ne!(world.crew[0].room_id, empty);
        assert!((world.crew[0].companionship - (0.9 + 1.0 / 1440.0)).abs() < 1e-12);
        assert!((world.crew[3].companionship - 0.4).abs() < 1e-12);
        let shared = 0.5 - 1.0 / 480.0;
        assert!((world.crew[1].companionship - shared).abs() < 1e-12);
        assert!((world.crew[4].companionship - shared).abs() < 1e-12);
    }

    #[test]
    fn isolation_slows_sleep_recovery() {
        let mut world = World::generate(22, 1_700_000_000).expect("layout");
        let berths: Vec<u32> = world
            .rooms
            .iter()
            .filter(|room| room.kind == RoomKind::Berth)
            .map(|room| room.id)
            .collect();
        assert!(berths.len() >= 2, "need two berths");
        let full_berth = berths[0];
        let lonely_berth = berths[1];
        let park = world.first_room(RoomKind::Corridor).expect("corridor");
        for index in 0..world.crew.len() {
            place(&mut world, index, park);
        }
        place(&mut world, 0, full_berth);
        place(&mut world, 1, lonely_berth);
        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        let off_watch = (480 + 1440 - minute % 1440) % 1440;
        world.crew[0].watch_offset_min = off_watch;
        world.crew[1].watch_offset_min = off_watch;
        world.crew[0].hunger = 0.2;
        world.crew[1].hunger = 0.2;
        world.crew[0].thirst = 0.2;
        world.crew[1].thirst = 0.2;
        world.crew[0].fatigue = 0.8;
        world.crew[1].fatigue = 0.8;
        world.crew[0].health = 1.0;
        world.crew[1].health = 1.0;
        world.crew[0].companionship = 0.0;
        world.crew[1].companionship = 0.9;
        world.crew[0].berth_id = full_berth;
        world.crew[1].berth_id = lonely_berth;

        world.step();

        let full_drop = 0.8 - world.crew[0].fatigue;
        let lonely_drop = 0.8 - world.crew[1].fatigue;
        assert!((full_drop - 1.0 / 480.0).abs() < 1e-12);
        assert!((lonely_drop - full_drop / 2.0).abs() < 1e-12);
        let head = world.first_room(RoomKind::Head).expect("head");
        assert_eq!(goal_of(&world, &world.crew[0], minute), head);
        assert_eq!(goal_of(&world, &world.crew[1], minute), head);
    }

    fn freeze_food_stations(world: &mut World) {
        world.jobs.clear();
        for station in &mut world.stations {
            station.recipe = None;
        }
        for crew in &mut world.crew {
            crew.hunger = 0.1;
            crew.thirst = 0.1;
        }
    }

    fn on_watch(minute: u32) -> u32 {
        (1440 - minute % 1440) % 1440
    }

    fn off_watch(minute: u32) -> u32 {
        (480 + 1440 - minute % 1440) % 1440
    }

    fn goal_of(world: &World, crew: &CrewMember, minute: u32) -> u32 {
        let adj = adjacency(&world.doors, world.rooms.len());
        let living = world.living_by_room();
        let social = world.social_rooms();
        let mut hops = HopCache::new(world.rooms.len());
        world.goal_room(crew, minute, &adj, &mut hops, &living, &social)
    }

    fn only_one_in(world: &mut World, index: usize, room_id: u32) {
        for other in 0..world.crew.len() {
            if other == index {
                place(world, other, room_id);
            } else {
                let berth = world.crew[other].berth_id;
                place(world, other, berth);
            }
        }
    }

    fn qty_in(world: &World, room_id: u32, good: Good) -> f64 {
        world
            .stocks
            .iter()
            .filter(|stock| stock.room_id == room_id && stock.good == good)
            .map(|stock| stock.qty)
            .sum()
    }

    fn seat(world: &mut World, clinic: u32, keep: &[usize]) {
        for index in 0..world.crew.len() {
            if keep.contains(&index) {
                place(world, index, clinic);
            } else {
                let berth = world.crew[index].berth_id;
                place(world, index, berth);
            }
        }
    }

    fn watch(world: &mut World, index: usize, on_duty: bool) {
        let minute = minute_of_day(world.last_tick_unix + STEP_SECONDS);
        world.crew[index].watch_offset_min = if on_duty {
            (1440 - minute % 1440) % 1440
        } else {
            (480 + 1440 - minute % 1440) % 1440
        };
        world.crew[index].health = 1.0;
        world.crew[index].hunger = 0.0;
        world.crew[index].thirst = 0.0;
    }

    fn place(world: &mut World, index: usize, room_id: u32) {
        let room = world.rooms[room_id as usize].clone();
        let (x, y) = polygon_centroid(&room.polygon);
        let crew = &mut world.crew[index];
        crew.room_id = room_id;
        crew.deck = room.deck;
        crew.x = x;
        crew.y = y;
    }

    fn capture_life_logs(run: impl FnOnce()) -> String {
        let buffer = Arc::new(Mutex::new(Vec::<u8>::new()));
        let writer = SharedWriter(Arc::clone(&buffer));
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::INFO)
            .without_time()
            .with_ansi(false)
            .with_target(true)
            .with_thread_ids(false)
            .with_thread_names(false)
            .with_file(false)
            .with_line_number(false)
            .with_writer(move || writer.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, run);
        let bytes = buffer.lock().expect("log buffer").clone();
        String::from_utf8(bytes).expect("log text")
    }

    fn assert_logged(logs: &str, event: &str, name: &str, parts: &[&str]) {
        let found = logs.lines().any(|line| {
            line.contains("timehelm::life")
                && line.contains(&format!("{event}:"))
                && line.contains(&format!("name=\"{name}\""))
                && parts.iter().all(|part| line.contains(part))
        });
        assert!(
            found,
            "no {event} line for {name} including {parts:?}\n{logs}"
        );
    }

    fn assert_ship_logged(logs: &str, event: &str, parts: &[&str]) {
        let found = logs.lines().any(|line| {
            line.contains("timehelm::life")
                && line.contains(&format!("{event}:"))
                && parts.iter().all(|part| line.contains(part))
        });
        assert!(found, "no {event} line including {parts:?}\n{logs}");
    }

    fn count_life(logs: &str, needle: &str) -> usize {
        logs.lines().filter(|line| line.contains(needle)).count()
    }

    #[derive(Clone)]
    struct SharedWriter(Arc<Mutex<Vec<u8>>>);

    impl Write for SharedWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().expect("log buffer").extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn corridor_neighbor(world: &World, room_id: u32) -> Option<Room> {
        neighbor_ids(world, room_id)
            .find_map(|other| {
                world
                    .rooms
                    .iter()
                    .find(|room| room.id == other && room.kind == RoomKind::Corridor)
            })
            .cloned()
    }

    fn neighbor_ids(world: &World, room_id: u32) -> impl Iterator<Item = u32> + '_ {
        world.doors.iter().filter_map(move |door| {
            if door.from_room == room_id {
                Some(door.to_room)
            } else if door.to_room == room_id {
                Some(door.from_room)
            } else {
                None
            }
        })
    }

    fn door_between(world: &World, left: u32, right: u32) -> bool {
        world.doors.iter().any(|door| {
            (door.from_room == left && door.to_room == right)
                || (door.from_room == right && door.to_room == left)
        })
    }

    fn door_midpoint(world: &World, room_id: u32) -> Option<[f32; 2]> {
        let room = world.rooms.iter().find(|room| room.id == room_id)?;
        neighbor_ids(world, room_id).find_map(|other| {
            let neighbor = world.rooms.iter().find(|candidate| candidate.id == other)?;
            shared_edge_span(&room.polygon, &neighbor.polygon).map(|span| span.midpoint())
        })
    }

    fn beyond(door: [f32; 2], inside: [f32; 2], distance: f32) -> [f32; 2] {
        let dx = door[0] - inside[0];
        let dy = door[1] - inside[1];
        let len = (dx * dx + dy * dy).sqrt().max(0.001);
        [door[0] + dx / len * distance, door[1] + dy / len * distance]
    }

    fn room_contains(room: &Room, x: f32, y: f32) -> bool {
        let hull: Vec<Vec2> = room
            .polygon
            .iter()
            .map(|point| Vec2::new(point[0], point[1]))
            .collect();
        point_in_polygon(Vec2::new(x, y), &hull)
    }

    fn unreachable_names(world: &World, start: u32) -> Vec<String> {
        let adj = adjacency(&world.doors, world.rooms.len());
        let mut seen = vec![false; world.rooms.len()];
        let mut queue = std::collections::VecDeque::new();
        queue.push_back(start);
        seen[start as usize] = true;
        while let Some(node) = queue.pop_front() {
            for &next in &adj[node as usize] {
                if !seen[next as usize] {
                    seen[next as usize] = true;
                    queue.push_back(next);
                }
            }
        }
        world
            .rooms
            .iter()
            .filter(|room| !seen[room.id as usize])
            .take(8)
            .map(|room| format!("{}#{} d{}", room.name, room.id, room.deck))
            .collect()
    }

    fn reachable_from(world: &World, start: u32) -> usize {
        let adj = adjacency(&world.doors, world.rooms.len());
        let mut seen = vec![false; world.rooms.len()];
        let mut queue = std::collections::VecDeque::new();
        queue.push_back(start);
        seen[start as usize] = true;
        while let Some(node) = queue.pop_front() {
            for &next in &adj[node as usize] {
                if !seen[next as usize] {
                    seen[next as usize] = true;
                    queue.push_back(next);
                }
            }
        }
        seen.into_iter().filter(|yes| *yes).count()
    }

    #[test]
    fn ten_thousand_people_share_cabins_at_most_four() {
        let world = World::generate(1, 1_700_000_000).expect("layout");
        assert_eq!(world.crew.len(), POPULATION);
        assert!(world.crew[..CREW_COUNT]
            .iter()
            .any(|crew| crew.station_id.is_some()));
        assert!(world.crew[CREW_COUNT..]
            .iter()
            .all(|crew| crew.station_id.is_none()));
        let berths = world
            .rooms
            .iter()
            .filter(|room| room.kind == RoomKind::Berth)
            .count();
        assert!(berths > 0);
        assert!(berths * SLEEPERS_PER_BERTH >= POPULATION);
        let mut occupancy = vec![0usize; world.rooms.len()];
        for crew in &world.crew {
            occupancy[crew.berth_id as usize] += 1;
        }
        let fullest = occupancy.iter().copied().max().unwrap_or(0);
        assert!(
            fullest <= SLEEPERS_PER_BERTH,
            "a cabin holds {fullest} sleepers"
        );
        assert!(world
            .crew
            .iter()
            .any(|crew| crew.name.starts_with("Passenger ")));
        assert_eq!(world.crew[0].name, "Amina Okonkwo");
    }

    #[test]
    fn people_sleep_in_their_berths_at_florida_night() {
        let start = crate::unix_at_florida_minute(2026, 12, 26, 23 * 60).expect("23:00");
        let mut world = World::generate(8, start).expect("layout");
        assert!(crate::is_florida_night(world.last_tick_unix + STEP_SECONDS));
        world.step();
        let sleeping = world
            .crew
            .iter()
            .filter(|crew| crew.health > 0.0 && crew.activity == Activity::Sleeping)
            .count();
        let in_berth = world
            .crew
            .iter()
            .filter(|crew| crew.health > 0.0 && crew.room_id == crew.berth_id)
            .count();
        let clinic_on_duty = world
            .crew
            .iter()
            .filter(|crew| crew.health > 0.0 && on_duty(crew, minute_of_day(world.last_tick_unix)))
            .count();
        assert_eq!(in_berth, POPULATION - clinic_on_duty);
        assert_eq!(sleeping, POPULATION - clinic_on_duty);
        assert!(world.crew.iter().all(|crew| {
            crew.activity != Activity::Working
                || (crew.department == Department::Clinic
                    && on_duty(crew, minute_of_day(world.last_tick_unix)))
        }));
        assert!(
            clinic_on_duty > 0,
            "the emergency centre keeps a night watch"
        );
    }

    #[test]
    fn florida_minute_zero_is_local_midnight_not_utc() {
        let midnight = crate::unix_at_florida_minute(2026, 1, 15, 0).expect("midnight");
        assert_eq!(minute_of_day(midnight), 0);
        assert_ne!(
            u32::try_from(midnight.div_euclid(60).rem_euclid(1440)).unwrap_or(0),
            0
        );
        let world = World::generate(2, midnight - STEP_SECONDS).expect("layout");
        assert_eq!(
            world.snapshot().clock_utc,
            crate::format_unix_florida(midnight - STEP_SECONDS)
        );
        assert!(world.snapshot().clock_utc.ends_with(" EST"));
    }

    #[test]
    fn a_passenger_walks_back_to_berth_and_sleeps_at_florida_night() {
        let start = crate::unix_at_florida_minute(2026, 12, 26, 23 * 60).expect("23:00");
        let mut world = World::generate(8, start).expect("layout");
        let passenger = CREW_COUNT;
        let berth = world.crew[passenger].berth_id;
        let corridor = world
            .rooms
            .iter()
            .find(|room| room.kind == RoomKind::Corridor && room.deck == world.crew[passenger].deck)
            .expect("corridor")
            .id;
        place(&mut world, passenger, corridor);
        world.crew[passenger].hunger = 0.2;
        world.crew[passenger].thirst = 0.2;
        world.crew[passenger].health = 1.0;
        for _ in 0..40 {
            world.step();
            if world.crew[passenger].room_id == berth
                && world.crew[passenger].activity == Activity::Sleeping
            {
                return;
            }
        }
        panic!(
            "passenger stayed in room {} activity {:?}",
            world.crew[passenger].room_id, world.crew[passenger].activity
        );
    }

    #[test]
    fn weekly_tender_delivers_food_on_florida_monday_morning() {
        let start = crate::unix_at_florida_minute(2026, 12, 28, 7 * 60 + 59).expect("monday 07:59");
        let mut world = World::generate(61, start).expect("layout");
        freeze_food_stations(&mut world);
        let flour_before = world.total(Good::FlourKg);
        let veg_before = world.total(Good::VegetablesKg);
        let salt_before = world.total(Good::SaltKg);
        let cash_before = world.economy.cash_usd;
        world.step();
        assert!(crate::is_tender_arrival(world.last_tick_unix));
        assert!(
            world.total(Good::FlourKg) > flour_before + 1_000.0,
            "tender flour {} from {flour_before}",
            world.total(Good::FlourKg)
        );
        assert!(world.total(Good::VegetablesKg) > veg_before + 1_000.0);
        assert!(world.total(Good::SaltKg) > salt_before + 100.0);
        assert!(world.economy.cash_usd < cash_before);
        assert_eq!(
            world.economy.last_tender_week,
            crate::florida_week_monday(world.last_tick_unix)
        );
    }

    #[test]
    fn tender_does_not_deliver_food_on_tuesday_morning() {
        let start =
            crate::unix_at_florida_minute(2026, 12, 29, 7 * 60 + 59).expect("tuesday 07:59");
        let mut world = World::generate(62, start).expect("layout");
        freeze_food_stations(&mut world);
        let flour_before = world.total(Good::FlourKg);
        world.step();
        assert!(!crate::is_tender_arrival(world.last_tick_unix));
        assert!((world.total(Good::FlourKg) - flour_before).abs() < 1e-6);
    }

    #[test]
    fn empty_cash_blocks_the_weekly_tender() {
        let start = crate::unix_at_florida_minute(2026, 12, 28, 7 * 60 + 59).expect("monday 07:59");
        let mut world = World::generate(63, start).expect("layout");
        freeze_food_stations(&mut world);
        world.economy.cash_usd = 0.0;
        let flour_before = world.total(Good::FlourKg);
        let veg_before = world.total(Good::VegetablesKg);
        world.step();
        assert!((world.total(Good::FlourKg) - flour_before).abs() < 1e-6);
        assert!((world.total(Good::VegetablesKg) - veg_before).abs() < 1e-6);
        assert!(world.economy.cash_usd <= 0.0);
    }

    #[test]
    fn short_cash_buys_only_a_fraction_of_the_tender() {
        let start = crate::unix_at_florida_minute(2026, 12, 28, 7 * 60 + 59).expect("monday 07:59");
        let mut world = World::generate(64, start).expect("layout");
        freeze_food_stations(&mut world);
        let mut order = crate::weekly_tender_order();
        if let Some(lng) = order.iter_mut().find(|line| line.good == Good::LngKg) {
            lng.qty = lng
                .qty
                .min(crate::economy::lng_room_kg(world.total(Good::LngKg)));
        }
        for line in &mut order {
            line.qty = line.qty.min(world.island.stock(line.good));
        }
        let invoice = crate::economy::tender_invoice_usd(&order);
        world.economy.cash_usd = invoice * 0.5;
        let flour_before = world.total(Good::FlourKg);
        let flour_order = order
            .iter()
            .find(|line| line.good == Good::FlourKg)
            .expect("flour")
            .qty;
        world.step();
        let delivered = world.total(Good::FlourKg) - flour_before;
        assert!(
            delivered > flour_order * 0.4 && delivered < flour_order * 0.55,
            "partial tender delivered {delivered} kg flour from a {flour_order} kg order"
        );
        assert!(world.economy.cash_usd.abs() < 1.0);
    }

    #[test]
    fn low_food_stores_cut_onboard_spend_and_hotel_quality() {
        let start =
            crate::unix_at_florida_minute(2026, 12, 26, 23 * 60 + 59).expect("saturday 23:59");
        let mut world = World::generate(65, start).expect("layout");
        world.stocks.retain(|stock| {
            !matches!(
                stock.good,
                Good::MealKg | Good::BreadKg | Good::FishKg | Good::VegetablesKg
            )
        });
        let cash_before = world.economy.cash_usd;
        world.step();
        assert_eq!(minute_of_day(world.last_tick_unix), 0);
        let hungry_gain = world.economy.cash_usd - cash_before;

        let mut fed = World::generate(66, start).expect("layout");
        let fed_before = fed.economy.cash_usd;
        fed.step();
        let fed_gain = fed.economy.cash_usd - fed_before;
        assert!(
            hungry_gain < fed_gain,
            "hungry hotel gained {hungry_gain}, fed hotel gained {fed_gain}"
        );
        assert!(world.food_days() < 3.0);
        assert!(crate::hotel_quality(world.food_days(), world.water_days(), false) < 1.0);
    }

    #[test]
    fn hydrate_economy_seeds_cash_on_a_save_that_predates_the_ledger() {
        let mut world = World::generate(67, 1_700_000_000).expect("layout");
        world.economy = HotelEconomy::default();
        world.hydrate_economy();
        assert!(world.economy.ready);
        assert!((world.economy.cash_usd - crate::OPENING_CASH_USD).abs() < 1e-9);
    }

    #[test]
    fn tender_bunkers_lng_when_the_tanks_have_room() {
        let start = crate::unix_at_florida_minute(2026, 12, 28, 7 * 60 + 59).expect("monday 07:59");
        let mut world = World::generate(68, start).expect("layout");
        freeze_food_stations(&mut world);
        world.stocks.retain(|stock| stock.good != Good::LngKg);
        world.add_stock(
            world.first_room(RoomKind::FuelStore).expect("fuel"),
            Good::LngKg,
            10_000.0,
        );
        world.step();
        assert!(world.total(Good::LngKg) > 10_000.0);
    }

    #[test]
    fn generated_world_places_the_supply_island() {
        let world = World::generate(70, 1_700_000_000).expect("layout");
        assert!(world.island.ready);
        assert_eq!(world.island.population, crate::ISLAND_POPULATION as u32);
        assert_eq!(world.island.living, crate::ISLAND_POPULATION as u32);
        assert!((world.island.side_m - crate::ISLAND_SIDE_M).abs() < 1e-9);
        assert!((crate::island_distance_m() - crate::ISLAND_DISTANCE_M).abs() < 1e-6);
        assert_eq!(world.crew.len(), POPULATION);
        assert_eq!(
            world.crew.len() + world.island.living as usize,
            crate::COMBINED_POPULATION
        );
    }

    #[test]
    fn monday_tender_loads_food_and_fuel_from_the_island() {
        let start = crate::unix_at_florida_minute(2026, 12, 28, 7 * 60 + 59).expect("monday 07:59");
        let mut world = World::generate(71, start).expect("layout");
        freeze_food_stations(&mut world);
        let island_flour = world.island.stores.flour_kg;
        let island_lng = world.island.warehouse.lng_kg;
        let ship_flour = world.total(Good::FlourKg);
        world.step();
        assert!(crate::is_tender_arrival(world.last_tick_unix));
        assert!(world.total(Good::FlourKg) > ship_flour + 1_000.0);
        assert!(world.island.stores.flour_kg < island_flour);
        assert!(world.island.warehouse.lng_kg < island_lng);
        assert!(world.total(Good::TimberKg) > 2500.0);
        assert!(world.total(Good::MetalKg) > 900.0);
    }

    #[test]
    fn empty_island_stores_keep_the_tender_from_inventing_food() {
        let start = crate::unix_at_florida_minute(2026, 12, 28, 7 * 60 + 59).expect("monday 07:59");
        let mut world = World::generate(72, start).expect("layout");
        freeze_food_stations(&mut world);
        world.island.stores.flour_kg = 0.0;
        world.island.stores.vegetables_kg = 0.0;
        world.island.stores.fish_kg = 0.0;
        let flour_before = world.total(Good::FlourKg);
        world.step();
        assert!((world.total(Good::FlourKg) - flour_before).abs() < 1.0);
    }

    #[test]
    fn monday_tender_does_not_request_island_fish_and_ship_fishery_still_lands_catch() {
        assert!(
            crate::weekly_tender_order()
                .iter()
                .all(|line| line.good != Good::FishKg),
            "Monday tender still orders fish the island cannot supply"
        );
        let start = crate::unix_at_florida_minute(2026, 12, 28, 7 * 60 + 59).expect("monday 07:59");
        let mut world = World::generate(74, start).expect("layout");
        freeze_food_stations(&mut world);
        assert!(world.island.stores.fish_kg.abs() < 1e-9);
        assert!(world.island.stock(Good::FishKg).abs() < 1e-9);
        let fish_before = world.total(Good::FishKg);
        world.step();
        assert!(crate::is_tender_arrival(world.last_tick_unix));
        assert!(world.island.stores.fish_kg.abs() < 1e-9);
        assert!(
            world.total(Good::FishKg) < fish_before + 100.0,
            "tender added island fish: {} from {fish_before}",
            world.total(Good::FishKg)
        );

        let caught = fish_caught(&world, 0.0, 1.0);
        assert!(
            caught > 0.0,
            "ship fishery landed {caught} kg after the Monday tender"
        );
    }

    #[test]
    fn hydrate_island_seeds_a_save_that_predates_the_island() {
        let mut world = World::generate(73, 1_700_000_000).expect("layout");
        world.island = crate::island::Island::default();
        world.hydrate_island();
        assert!(world.island.ready);
        assert_eq!(world.island.living, crate::ISLAND_POPULATION as u32);
        assert!(world.island.warehouse.iron_kg > 0.0);
    }

    #[test]
    fn hotel_draw_and_a_drink_become_wastewater() {
        let mut world = World::generate(80, 1_700_000_000).expect("layout");
        let store = world.first_room(RoomKind::WaterStore).expect("store");
        place(&mut world, 0, store);
        world.crew[0].thirst = 0.9;
        world.crew[0].hunger = 0.0;
        let sewage_before = world.total(Good::WastewaterL);
        world.step();
        assert!(world.total(Good::WastewaterL) > sewage_before + 0.12);
    }

    #[test]
    fn a_short_hvac_bus_warms_the_cabins() {
        let mut world = World::generate(81, 1_700_000_000).expect("layout");
        world.support.hvac_ok = false;
        world.solar_kw = 0.0;
        world.support.switchgear_ok = false;
        for engine in &mut world.support.engines {
            engine.online = false;
        }
        let before = world.support.cabin_temp_c;
        world.step();
        assert!(
            world.support.cabin_temp_c > before,
            "cabin {} from {before}",
            world.support.cabin_temp_c
        );
        assert!(world.snapshot().totals.cabin_temp_c > before);
    }

    #[test]
    fn midnight_boil_off_and_spoilage_leave_compost_and_less_lng() {
        let start =
            crate::unix_at_florida_minute(2026, 1, 15, 23 * 60 + 59).expect("florida 23:59");
        let mut world = World::generate(82, start).expect("layout");
        let lng_before = world.total(Good::LngKg);
        let compost_before = world.total(Good::CompostKg);
        world.step();
        assert_eq!(minute_of_day(world.last_tick_unix), 0);
        assert!(world.total(Good::LngKg) < lng_before);
        assert!(world.total(Good::CompostKg) >= compost_before);
        assert!(world.support.labor_hours_yesterday >= 0.0);
        assert!(world.snapshot().totals.scarcity_index >= 1.0);
    }

    #[test]
    fn workshop_batches_wear_tools_into_scrap() {
        let mut world = World::generate(83, 1_700_000_000).expect("layout");
        let tools_before = world.total(Good::ToolKg);
        let scrap_before = world.total(Good::ScrapKg);
        world.finish_recipe(
            world.first_room(RoomKind::Sewing).expect("sewing"),
            RecipeId::SpinCloth,
        );
        assert!(world.total(Good::ToolKg) < tools_before);
        assert!(world.total(Good::ScrapKg) > scrap_before);
    }

    #[test]
    fn water_tanks_refuse_a_fill_past_capacity() {
        let mut world = World::generate(84, 1_700_000_000).expect("layout");
        let store = world.first_room(RoomKind::WaterStore).expect("store");
        world.add_stock(store, Good::WaterL, crate::WATER_STORE_CAP_L);
        assert!(world.water_in_stores() <= crate::WATER_STORE_CAP_L + 1e-6);
        assert!((world.room_qty(store, Good::WaterL) - crate::WATER_STORE_CAP_L).abs() < 1e-3);
    }

    #[test]
    fn full_tanks_leave_desalinated_water_in_the_plant() {
        let mut world = World::generate(87, 1_700_000_000).expect("layout");
        let store = world.first_room(RoomKind::WaterStore).expect("store");
        let desal = world.first_room(RoomKind::Desalination).expect("desal");
        world.add_stock(store, Good::WaterL, crate::WATER_STORE_CAP_L);
        let before = world.room_qty(desal, Good::WaterL);
        world.finish_recipe(desal, RecipeId::Desalinate);
        assert!(world.room_qty(desal, Good::WaterL) > before);
        world.distribute_fresh_water(10_000.0);
        assert!(world.room_qty(desal, Good::WaterL) > before);
        assert!(world.water_in_stores() <= crate::WATER_STORE_CAP_L + 1e-6);
    }

    #[test]
    fn two_closed_days_keep_both_lng_burns_until_posted() {
        let start =
            crate::unix_at_florida_minute(2026, 1, 15, 23 * 60 + 59).expect("florida 23:59");
        let mut world = World::generate(88, start).expect("layout");
        world.step();
        let first = world.support.lng_burned_yesterday_kg;
        assert!(first > 0.0);
        assert!((world.support.lng_burn_unposted_kg - first).abs() < 1e-6);
        world.support.lng_burned_today_kg = 50.0;
        world.last_tick_unix =
            crate::unix_at_florida_minute(2026, 1, 17, 0).expect("second midnight");
        world.tick_processes(0);
        assert!((world.support.lng_burned_yesterday_kg - 50.0).abs() < 1e-6);
        assert!((world.support.lng_burn_unposted_kg - (first + 50.0)).abs() < 1e-6);
        world.clear_posted_lng_burn();
        assert_eq!(world.support.lng_burn_unposted_kg, 0.0);
    }

    #[test]
    fn a_closed_zero_labor_day_does_not_show_today_hours() {
        let start =
            crate::unix_at_florida_minute(2026, 1, 15, 23 * 60 + 59).expect("florida 23:59");
        let mut world = World::generate(89, start).expect("layout");
        world.step();
        world.support.labor_hours_yesterday = 0.0;
        world.support.labor_minutes_today = 90.0;
        assert_eq!(world.snapshot().totals.labor_hours, 0.0);
    }

    #[test]
    fn scarcity_food_days_use_the_roster_count() {
        let mut world = World::generate(90, 1_700_000_000).expect("layout");
        world.crew[0].health = 0.0;
        world.stocks.retain(|stock| {
            !matches!(
                stock.good,
                Good::MealKg | Good::BreadKg | Good::FishKg | Good::VegetablesKg
            )
        });
        world.step();
        let expected = crate::processes::scarcity_index(
            world.food_days(),
            world.water_days(),
            crate::processes::lng_days(world.total(Good::LngKg), world.crew.len()),
        );
        assert!((world.support.scarcity_index - expected).abs() < 1e-9);
    }

    #[test]
    fn dry_crops_gain_stress_and_lose_progress() {
        let mut world = World::generate(85, 1_700_000_000).expect("layout");
        world.stocks.retain(|stock| stock.good != Good::WaterL);
        let room_id = world.crops[0].room_id;
        world.crops[0].progress_days = 1.0;
        world.support.crop_stress = vec![crate::CropStress {
            room_id,
            stress_days: crate::processes::CROP_STRESS_DAYS + 0.1,
        }];
        let minute = 10 * 60;
        if let Some(crew) = world.crew.iter_mut().find(|crew| {
            crew.station_id.is_some_and(|station_id| {
                world
                    .stations
                    .get(station_id as usize)
                    .is_some_and(|station| station.room_id == room_id)
            })
        }) {
            crew.watch_offset_min = on_shift_offset(minute);
            crew.hunger = 0.0;
            crew.thirst = 0.0;
            crew.health = 1.0;
            let id = crew.id as usize;
            place(&mut world, id, room_id);
        }
        world.tick_hydro(minute, 1.0);
        assert!(world.crop_stress_days(room_id) > crate::processes::CROP_STRESS_DAYS);
        assert!(world.crops[0].progress_days < 1.0);
    }

    #[test]
    fn scarcity_prices_rise_when_food_stores_are_empty() {
        let mut world = World::generate(86, 1_700_000_000).expect("layout");
        world.stocks.retain(|stock| {
            !matches!(
                stock.good,
                Good::MealKg | Good::BreadKg | Good::FishKg | Good::VegetablesKg
            )
        });
        world.step();
        assert!(world.support.scarcity_index > 1.0);
        assert!(
            crate::scarcity_mj(Good::FlourKg, world.support.scarcity_index)
                > crate::catalog_mj(Good::FlourKg)
        );
    }
}
