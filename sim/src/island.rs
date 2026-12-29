//! A 10 km island 25 km from the ship, with farms, factories, and finite warehouses.
//!
//! Local extraction is limited to healthy soil, a small woodland, a granite quarry,
//! and Mediterranean rainfall. Iron, rare earths, copper, medical chemicals, salt,
//! yeast, LNG, and household consumables come from imported warehouse stocks
//! and fall as factories, island households, and the weekly tender draw them down.

use serde::{Deserialize, Serialize};

use crate::economy::{
    household_kg_per_person_day, MEDICAL_KG_PER_WEEK, SALT_KG_PER_WEEK, WEEKLY_LNG_KG,
    YEAST_KG_PER_WEEK,
};
use crate::florida::POPULATION;
use crate::hull::{SHIP_BEAM_M, SHIP_LENGTH_M};
use crate::kinds::{Good, HOUSEHOLD_CONSUMABLES};
use crate::support::water_l_per_person_day;

/// Island side, metres. 10 km by 10 km.
pub const ISLAND_SIDE_M: f64 = 10_000.0;
/// Distance from the ship centre to the island centre, metres.
pub const ISLAND_DISTANCE_M: f64 = 25_000.0;
/// People living on the island.
pub const ISLAND_POPULATION: usize = 10_000;
/// Island plus ship.
pub const COMBINED_POPULATION: usize = POPULATION + ISLAND_POPULATION;
/// Days the opening warehouses and local production are sized to cover.
pub const SUPPLY_PERIOD_DAYS: u32 = 90;
/// Warehouse horizon for mined goods, days.
pub const WAREHOUSE_HORIZON_DAYS: u32 = 180;

/// Mediterranean rainfall, millimetres per year.
pub const RAINFALL_MM_PER_YEAR: f64 = 600.0;
/// Share of rainfall the cisterns and fields actually catch.
pub const CATCHMENT_FRACTION: f64 = 0.08;

const GRAIN_HA: f64 = 1_200.0;
const VEGETABLE_HA: f64 = 400.0;
const FIBRE_HA: f64 = 200.0;
const WOODLAND_HA: f64 = 500.0;
/// Wheat, kilograms per hectare per day, Mediterranean dry-farmed yield.
const GRAIN_KG_PER_HA_DAY: f64 = 12.0;
/// Vegetables and orchard fruit, kilograms per hectare per day.
const VEGETABLE_KG_PER_HA_DAY: f64 = 60.0;
/// Flax fibre, kilograms per hectare per day.
const FIBRE_KG_PER_HA_DAY: f64 = 4.0;
/// Standing timber growth, kilograms per hectare per day.
const TIMBER_GROWTH_KG_PER_HA_DAY: f64 = 8.0;
/// Daily timber harvest cap, kilograms.
const TIMBER_HARVEST_KG_PER_DAY: f64 = 2_500.0;
/// Daily granite cut, kilograms.
const GRANITE_CUT_KG_PER_DAY: f64 = 20_000.0;
/// Opening quarry reserve, kilograms. Local stone, not an imported warehouse.
const GRANITE_RESERVE_KG: f64 = 50_000_000.0;
/// Opening standing timber, kilograms.
const OPENING_TIMBER_KG: f64 = 400_000.0;
/// Daily island bake, kilograms of flour. Caps salt and yeast warehouse draw.
const BAKE_FLOUR_KG_PER_DAY: f64 = 2_000.0;
/// Salt used by that bake, kilograms per day.
const BAKE_SALT_KG_PER_DAY: f64 = BAKE_FLOUR_KG_PER_DAY * 0.02;
/// Yeast used by that bake, kilograms per day.
const BAKE_YEAST_KG_PER_DAY: f64 = BAKE_FLOUR_KG_PER_DAY * 0.01;
/// Foundry iron draw, kilograms per day, when the warehouse still holds iron.
const IRON_KG_PER_DAY: f64 = 400.0;
/// Rare-earth draw for tools and fittings, kilograms per day.
const RARE_EARTH_KG_PER_DAY: f64 = 8.0;
/// Copper draw, kilograms per day.
const COPPER_KG_PER_DAY: f64 = 40.0;
/// Medical chemicals consumed by island and ship clinics, kilograms per day.
const MEDICAL_KG_PER_DAY: f64 = 20.0;
/// Metal recovered from one kilogram of warehouse iron.
const METAL_PER_IRON: f64 = 0.90;
/// Island diet from soil crops: flour and vegetables covering the 0.80 kg fallback.
const FLOUR_KG_PER_PERSON_DAY: f64 = 0.40;
const VEG_KG_PER_PERSON_DAY: f64 = 0.40;

/// Axis-aligned island in ship metres. Origin is the aft-starboard corner of the hull.
pub fn island_origin() -> [f64; 2] {
    let [cx, cy] = island_center();
    [cx - ISLAND_SIDE_M * 0.5, cy - ISLAND_SIDE_M * 0.5]
}

pub fn island_center() -> [f64; 2] {
    [
        f64::from(SHIP_LENGTH_M) * 0.5,
        f64::from(SHIP_BEAM_M) * 0.5 + ISLAND_DISTANCE_M,
    ]
}

pub fn ship_center() -> [f64; 2] {
    [f64::from(SHIP_LENGTH_M) * 0.5, f64::from(SHIP_BEAM_M) * 0.5]
}

pub fn island_distance_m() -> f64 {
    let [sx, sy] = ship_center();
    let [ix, iy] = island_center();
    let dx = ix - sx;
    let dy = iy - sy;
    (dx * dx + dy * dy).sqrt()
}

/// Daily rainfall catch, litres.
pub fn rainfall_catch_l_per_day() -> f64 {
    let area_m2 = ISLAND_SIDE_M * ISLAND_SIDE_M;
    let metres = RAINFALL_MM_PER_YEAR / 1000.0;
    area_m2 * metres * CATCHMENT_FRACTION * 1000.0 / 365.0
}

/// Opening warehouse stocks of goods the island cannot mine.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WarehouseStocks {
    pub iron_kg: f64,
    pub rare_earth_kg: f64,
    pub copper_kg: f64,
    pub medical_kg: f64,
    pub lng_kg: f64,
    #[serde(default)]
    pub salt_kg: f64,
    #[serde(default)]
    pub yeast_kg: f64,
    #[serde(default)]
    pub soap_kg: f64,
    #[serde(default)]
    pub shampoo_kg: f64,
    #[serde(default)]
    pub toothpaste_kg: f64,
    #[serde(default)]
    pub deodorant_kg: f64,
    #[serde(default)]
    pub toilet_paper_kg: f64,
    #[serde(default)]
    pub tissue_kg: f64,
    #[serde(default)]
    pub paper_towel_kg: f64,
    #[serde(default)]
    pub laundry_detergent_kg: f64,
    #[serde(default)]
    pub dish_soap_kg: f64,
    #[serde(default)]
    pub cleaner_kg: f64,
    #[serde(default)]
    pub trash_bag_kg: f64,
    #[serde(default)]
    pub towel_kg: f64,
}

impl WarehouseStocks {
    pub fn opening() -> Self {
        let days = f64::from(WAREHOUSE_HORIZON_DAYS);
        let weeks = days / 7.0;
        Self {
            iron_kg: IRON_KG_PER_DAY * days,
            rare_earth_kg: RARE_EARTH_KG_PER_DAY * days,
            copper_kg: COPPER_KG_PER_DAY * days,
            medical_kg: MEDICAL_KG_PER_DAY * days + MEDICAL_KG_PER_WEEK * weeks,
            lng_kg: WEEKLY_LNG_KG * weeks,
            salt_kg: BAKE_SALT_KG_PER_DAY * days + SALT_KG_PER_WEEK * weeks,
            yeast_kg: BAKE_YEAST_KG_PER_DAY * days + YEAST_KG_PER_WEEK * weeks,
            soap_kg: household_opening(Good::SoapKg, days),
            shampoo_kg: household_opening(Good::ShampooKg, days),
            toothpaste_kg: household_opening(Good::ToothpasteKg, days),
            deodorant_kg: household_opening(Good::DeodorantKg, days),
            toilet_paper_kg: household_opening(Good::ToiletPaperKg, days),
            tissue_kg: household_opening(Good::TissueKg, days),
            paper_towel_kg: household_opening(Good::PaperTowelKg, days),
            laundry_detergent_kg: household_opening(Good::LaundryDetergentKg, days),
            dish_soap_kg: household_opening(Good::DishSoapKg, days),
            cleaner_kg: household_opening(Good::CleanerKg, days),
            trash_bag_kg: household_opening(Good::TrashBagKg, days),
            towel_kg: household_opening(Good::TowelKg, days),
        }
    }

    fn household_mut(&mut self, good: Good) -> Option<&mut f64> {
        Some(match good {
            Good::SoapKg => &mut self.soap_kg,
            Good::ShampooKg => &mut self.shampoo_kg,
            Good::ToothpasteKg => &mut self.toothpaste_kg,
            Good::DeodorantKg => &mut self.deodorant_kg,
            Good::ToiletPaperKg => &mut self.toilet_paper_kg,
            Good::TissueKg => &mut self.tissue_kg,
            Good::PaperTowelKg => &mut self.paper_towel_kg,
            Good::LaundryDetergentKg => &mut self.laundry_detergent_kg,
            Good::DishSoapKg => &mut self.dish_soap_kg,
            Good::CleanerKg => &mut self.cleaner_kg,
            Good::TrashBagKg => &mut self.trash_bag_kg,
            Good::TowelKg => &mut self.towel_kg,
            _ => return None,
        })
    }

    fn household(&self, good: Good) -> f64 {
        match good {
            Good::SoapKg => self.soap_kg,
            Good::ShampooKg => self.shampoo_kg,
            Good::ToothpasteKg => self.toothpaste_kg,
            Good::DeodorantKg => self.deodorant_kg,
            Good::ToiletPaperKg => self.toilet_paper_kg,
            Good::TissueKg => self.tissue_kg,
            Good::PaperTowelKg => self.paper_towel_kg,
            Good::LaundryDetergentKg => self.laundry_detergent_kg,
            Good::DishSoapKg => self.dish_soap_kg,
            Good::CleanerKg => self.cleaner_kg,
            Good::TrashBagKg => self.trash_bag_kg,
            Good::TowelKg => self.towel_kg,
            _ => 0.0,
        }
    }
}

fn household_opening(good: Good, days: f64) -> f64 {
    COMBINED_POPULATION as f64 * household_kg_per_person_day(good) * days
}

/// Island stores of food, water, and goods made from local resources.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct IslandStores {
    pub flour_kg: f64,
    pub vegetables_kg: f64,
    pub fish_kg: f64,
    pub bread_kg: f64,
    pub water_l: f64,
    pub salt_kg: f64,
    pub yeast_kg: f64,
    pub fibre_kg: f64,
    pub cloth_kg: f64,
    pub garment_kg: f64,
    pub timber_kg: f64,
    pub plank_kg: f64,
    pub metal_kg: f64,
    pub tool_kg: f64,
    pub granite_kg: f64,
    pub nutrient_kg: f64,
    pub compost_kg: f64,
}

impl IslandStores {
    fn opening() -> Self {
        let people = COMBINED_POPULATION as f64;
        Self {
            flour_kg: people * FLOUR_KG_PER_PERSON_DAY * 14.0,
            vegetables_kg: people * VEG_KG_PER_PERSON_DAY * 14.0,
            fish_kg: 0.0,
            bread_kg: 20_000.0,
            water_l: people * water_l_per_person_day() * 20.0,
            salt_kg: 2_000.0,
            yeast_kg: 800.0,
            fibre_kg: 4_000.0,
            cloth_kg: 2_000.0,
            garment_kg: 3_000.0,
            timber_kg: 20_000.0,
            plank_kg: 8_000.0,
            metal_kg: 12_000.0,
            tool_kg: 1_500.0,
            granite_kg: 80_000.0,
            nutrient_kg: 6_000.0,
            compost_kg: 4_000.0,
        }
    }

    pub fn edible_kg(self) -> f64 {
        self.flour_kg + self.vegetables_kg + self.fish_kg + self.bread_kg
    }

    fn get(self, good: Good) -> f64 {
        match good {
            Good::FlourKg => self.flour_kg,
            Good::WaterL => self.water_l,
            Good::SaltKg => self.salt_kg,
            Good::YeastKg => self.yeast_kg,
            Good::BreadKg => self.bread_kg,
            Good::VegetablesKg => self.vegetables_kg,
            Good::FishKg => self.fish_kg,
            Good::FibreKg => self.fibre_kg,
            Good::ClothKg => self.cloth_kg,
            Good::GarmentKg => self.garment_kg,
            Good::TimberKg => self.timber_kg,
            Good::PlankKg => self.plank_kg,
            Good::MetalKg => self.metal_kg,
            Good::ToolKg => self.tool_kg,
            Good::MedicalKg | Good::LngKg => 0.0,
            Good::NutrientKg => self.nutrient_kg,
            Good::CompostKg => self.compost_kg,
            Good::GraniteKg => self.granite_kg,
            Good::MealKg
            | Good::ScrapKg
            | Good::IronKg
            | Good::RareEarthKg
            | Good::CopperKg
            | Good::SeawaterL
            | Good::BrineL
            | Good::WaterVaporKg
            | Good::WastewaterL
            | Good::ProcessLossKg
            | Good::SoapKg
            | Good::ShampooKg
            | Good::ToothpasteKg
            | Good::DeodorantKg
            | Good::ToiletPaperKg
            | Good::TissueKg
            | Good::PaperTowelKg
            | Good::LaundryDetergentKg
            | Good::DishSoapKg
            | Good::CleanerKg
            | Good::TrashBagKg
            | Good::TowelKg => 0.0,
        }
    }

    fn take(&mut self, good: Good, qty: f64) -> f64 {
        if qty <= 0.0 {
            return 0.0;
        }
        let available = self.get(good);
        let taken = available.min(qty);
        match good {
            Good::FlourKg => self.flour_kg -= taken,
            Good::WaterL => self.water_l -= taken,
            Good::SaltKg => self.salt_kg -= taken,
            Good::YeastKg => self.yeast_kg -= taken,
            Good::BreadKg => self.bread_kg -= taken,
            Good::VegetablesKg => self.vegetables_kg -= taken,
            Good::FishKg => self.fish_kg -= taken,
            Good::FibreKg => self.fibre_kg -= taken,
            Good::ClothKg => self.cloth_kg -= taken,
            Good::GarmentKg => self.garment_kg -= taken,
            Good::TimberKg => self.timber_kg -= taken,
            Good::PlankKg => self.plank_kg -= taken,
            Good::MetalKg => self.metal_kg -= taken,
            Good::ToolKg => self.tool_kg -= taken,
            Good::NutrientKg => self.nutrient_kg -= taken,
            Good::CompostKg => self.compost_kg -= taken,
            Good::GraniteKg => self.granite_kg -= taken,
            Good::MealKg
            | Good::ScrapKg
            | Good::MedicalKg
            | Good::LngKg
            | Good::IronKg
            | Good::RareEarthKg
            | Good::CopperKg
            | Good::SeawaterL
            | Good::BrineL
            | Good::WaterVaporKg
            | Good::WastewaterL
            | Good::ProcessLossKg
            | Good::SoapKg
            | Good::ShampooKg
            | Good::ToothpasteKg
            | Good::DeodorantKg
            | Good::ToiletPaperKg
            | Good::TissueKg
            | Good::PaperTowelKg
            | Good::LaundryDetergentKg
            | Good::DishSoapKg
            | Good::CleanerKg
            | Good::TrashBagKg
            | Good::TowelKg => {}
        }
        taken
    }
}

/// Persistent island. A save from before this field hydrates as not ready.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Island {
    pub origin_x_m: f64,
    pub origin_y_m: f64,
    pub side_m: f64,
    pub population: u32,
    pub living: u32,
    pub stores: IslandStores,
    pub warehouse: WarehouseStocks,
    pub standing_timber_kg: f64,
    pub quarry_reserve_kg: f64,
    pub iron_produced_kg: f64,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    starvation_remainder: f64,
    /// True after imported household goods have been placed in the warehouse.
    #[serde(default)]
    consumables_ready: bool,
}

impl Default for Island {
    fn default() -> Self {
        Self {
            origin_x_m: 0.0,
            origin_y_m: 0.0,
            side_m: 0.0,
            population: 0,
            living: 0,
            stores: IslandStores {
                flour_kg: 0.0,
                vegetables_kg: 0.0,
                fish_kg: 0.0,
                bread_kg: 0.0,
                water_l: 0.0,
                salt_kg: 0.0,
                yeast_kg: 0.0,
                fibre_kg: 0.0,
                cloth_kg: 0.0,
                garment_kg: 0.0,
                timber_kg: 0.0,
                plank_kg: 0.0,
                metal_kg: 0.0,
                tool_kg: 0.0,
                granite_kg: 0.0,
                nutrient_kg: 0.0,
                compost_kg: 0.0,
            },
            warehouse: WarehouseStocks {
                iron_kg: 0.0,
                rare_earth_kg: 0.0,
                copper_kg: 0.0,
                medical_kg: 0.0,
                lng_kg: 0.0,
                salt_kg: 0.0,
                yeast_kg: 0.0,
                soap_kg: 0.0,
                shampoo_kg: 0.0,
                toothpaste_kg: 0.0,
                deodorant_kg: 0.0,
                toilet_paper_kg: 0.0,
                tissue_kg: 0.0,
                paper_towel_kg: 0.0,
                laundry_detergent_kg: 0.0,
                dish_soap_kg: 0.0,
                cleaner_kg: 0.0,
                trash_bag_kg: 0.0,
                towel_kg: 0.0,
            },
            standing_timber_kg: 0.0,
            quarry_reserve_kg: 0.0,
            iron_produced_kg: 0.0,
            ready: false,
            starvation_remainder: 0.0,
            consumables_ready: false,
        }
    }
}

impl Island {
    pub fn open() -> Self {
        let [origin_x_m, origin_y_m] = island_origin();
        let mut island = Self {
            origin_x_m,
            origin_y_m,
            side_m: ISLAND_SIDE_M,
            population: ISLAND_POPULATION as u32,
            living: ISLAND_POPULATION as u32,
            stores: IslandStores::opening(),
            warehouse: WarehouseStocks::opening(),
            standing_timber_kg: OPENING_TIMBER_KG,
            quarry_reserve_kg: GRANITE_RESERVE_KG,
            iron_produced_kg: 0.0,
            ready: true,
            starvation_remainder: 0.0,
            consumables_ready: true,
        };
        island.stabilize();
        island
    }

    pub fn hydrate(&mut self) {
        if !self.ready {
            *self = Self::open();
            return;
        }
        if !self.consumables_ready {
            let opening = WarehouseStocks::opening();
            self.warehouse.soap_kg = opening.soap_kg;
            self.warehouse.shampoo_kg = opening.shampoo_kg;
            self.warehouse.toothpaste_kg = opening.toothpaste_kg;
            self.warehouse.deodorant_kg = opening.deodorant_kg;
            self.warehouse.toilet_paper_kg = opening.toilet_paper_kg;
            self.warehouse.tissue_kg = opening.tissue_kg;
            self.warehouse.paper_towel_kg = opening.paper_towel_kg;
            self.warehouse.laundry_detergent_kg = opening.laundry_detergent_kg;
            self.warehouse.dish_soap_kg = opening.dish_soap_kg;
            self.warehouse.cleaner_kg = opening.cleaner_kg;
            self.warehouse.trash_bag_kg = opening.trash_bag_kg;
            self.warehouse.towel_kg = opening.towel_kg;
            self.consumables_ready = true;
            self.stabilize();
        }
    }

    pub fn stock(&self, good: Good) -> f64 {
        match good {
            Good::IronKg => self.warehouse.iron_kg,
            Good::RareEarthKg => self.warehouse.rare_earth_kg,
            Good::CopperKg => self.warehouse.copper_kg,
            Good::MedicalKg => self.warehouse.medical_kg,
            Good::LngKg => self.warehouse.lng_kg,
            Good::SaltKg => self.warehouse.salt_kg + self.stores.salt_kg,
            Good::YeastKg => self.warehouse.yeast_kg + self.stores.yeast_kg,
            good if good.is_household_consumable() => self.warehouse.household(good),
            other => self.stores.get(other),
        }
    }

    /// Take up to `qty` for the weekly tender. Warehouse goods and island stores both count.
    pub fn take_for_tender(&mut self, good: Good, qty: f64) -> f64 {
        if qty <= 0.0 {
            return 0.0;
        }
        let taken = match good {
            Good::IronKg => take_qty(&mut self.warehouse.iron_kg, qty),
            Good::RareEarthKg => take_qty(&mut self.warehouse.rare_earth_kg, qty),
            Good::CopperKg => take_qty(&mut self.warehouse.copper_kg, qty),
            Good::MedicalKg => take_qty(&mut self.warehouse.medical_kg, qty),
            Good::LngKg => take_qty(&mut self.warehouse.lng_kg, qty),
            Good::SaltKg => {
                take_salt_or_yeast(&mut self.warehouse.salt_kg, &mut self.stores.salt_kg, qty)
            }
            Good::YeastKg => {
                take_salt_or_yeast(&mut self.warehouse.yeast_kg, &mut self.stores.yeast_kg, qty)
            }
            good if good.is_household_consumable() => {
                if let Some(stock) = self.warehouse.household_mut(good) {
                    take_qty(stock, qty)
                } else {
                    0.0
                }
            }
            other => self.stores.take(other, qty),
        };
        self.stabilize();
        taken
    }

    pub fn tick_minute(&mut self) {
        self.tick_fraction(1.0 / 1440.0);
    }

    pub fn tick_day(&mut self) {
        self.tick_fraction(1.0);
    }

    fn tick_fraction(&mut self, day_fraction: f64) {
        if !self.ready || day_fraction <= 0.0 {
            return;
        }
        let labor = if self.population == 0 {
            0.0
        } else {
            f64::from(self.living) / f64::from(self.population)
        };
        self.catch_rain(day_fraction);
        self.farm(day_fraction, labor);
        self.woodland(day_fraction, labor);
        self.quarry(day_fraction, labor);
        self.manufacture(day_fraction, labor);
        self.feed_islanders(day_fraction);
        self.stabilize();
    }

    /// Keep JSON persistence bit-stable. `serde_json` can otherwise nudge an f64 by one ulp.
    fn stabilize(&mut self) {
        self.origin_x_m = round6(self.origin_x_m);
        self.origin_y_m = round6(self.origin_y_m);
        self.side_m = round6(self.side_m);
        self.stores.flour_kg = round6(self.stores.flour_kg);
        self.stores.vegetables_kg = round6(self.stores.vegetables_kg);
        self.stores.fish_kg = round6(self.stores.fish_kg);
        self.stores.bread_kg = round6(self.stores.bread_kg);
        self.stores.water_l = round6(self.stores.water_l);
        self.stores.salt_kg = round6(self.stores.salt_kg);
        self.stores.yeast_kg = round6(self.stores.yeast_kg);
        self.stores.fibre_kg = round6(self.stores.fibre_kg);
        self.stores.cloth_kg = round6(self.stores.cloth_kg);
        self.stores.garment_kg = round6(self.stores.garment_kg);
        self.stores.timber_kg = round6(self.stores.timber_kg);
        self.stores.plank_kg = round6(self.stores.plank_kg);
        self.stores.metal_kg = round6(self.stores.metal_kg);
        self.stores.tool_kg = round6(self.stores.tool_kg);
        self.stores.granite_kg = round6(self.stores.granite_kg);
        self.stores.nutrient_kg = round6(self.stores.nutrient_kg);
        self.stores.compost_kg = round6(self.stores.compost_kg);
        self.warehouse.iron_kg = round6(self.warehouse.iron_kg);
        self.warehouse.rare_earth_kg = round6(self.warehouse.rare_earth_kg);
        self.warehouse.copper_kg = round6(self.warehouse.copper_kg);
        self.warehouse.medical_kg = round6(self.warehouse.medical_kg);
        self.warehouse.lng_kg = round6(self.warehouse.lng_kg);
        self.warehouse.salt_kg = round6(self.warehouse.salt_kg);
        self.warehouse.yeast_kg = round6(self.warehouse.yeast_kg);
        self.warehouse.soap_kg = round6(self.warehouse.soap_kg);
        self.warehouse.shampoo_kg = round6(self.warehouse.shampoo_kg);
        self.warehouse.toothpaste_kg = round6(self.warehouse.toothpaste_kg);
        self.warehouse.deodorant_kg = round6(self.warehouse.deodorant_kg);
        self.warehouse.toilet_paper_kg = round6(self.warehouse.toilet_paper_kg);
        self.warehouse.tissue_kg = round6(self.warehouse.tissue_kg);
        self.warehouse.paper_towel_kg = round6(self.warehouse.paper_towel_kg);
        self.warehouse.laundry_detergent_kg = round6(self.warehouse.laundry_detergent_kg);
        self.warehouse.dish_soap_kg = round6(self.warehouse.dish_soap_kg);
        self.warehouse.cleaner_kg = round6(self.warehouse.cleaner_kg);
        self.warehouse.trash_bag_kg = round6(self.warehouse.trash_bag_kg);
        self.warehouse.towel_kg = round6(self.warehouse.towel_kg);
        self.starvation_remainder = round6(self.starvation_remainder);
        self.standing_timber_kg = round6(self.standing_timber_kg);
        self.quarry_reserve_kg = round6(self.quarry_reserve_kg);
        self.iron_produced_kg = round6(self.iron_produced_kg);
    }

    fn catch_rain(&mut self, day_fraction: f64) {
        self.stores.water_l += rainfall_catch_l_per_day() * day_fraction;
    }

    fn farm(&mut self, day_fraction: f64, labor: f64) {
        let scale = day_fraction * labor;
        self.stores.flour_kg += GRAIN_HA * GRAIN_KG_PER_HA_DAY * scale;
        self.stores.vegetables_kg += VEGETABLE_HA * VEGETABLE_KG_PER_HA_DAY * scale;
        self.stores.fibre_kg += FIBRE_HA * FIBRE_KG_PER_HA_DAY * scale;
        let compost = (GRAIN_HA + VEGETABLE_HA) * 0.4 * scale;
        self.stores.compost_kg += compost;
        let nutrient_need = VEGETABLE_HA * 0.02 * scale;
        let used = self.stores.nutrient_kg.min(nutrient_need);
        self.stores.nutrient_kg -= used;
        let composted = self.stores.compost_kg.min(compost * 0.5);
        self.stores.compost_kg -= composted;
        self.stores.nutrient_kg += composted * 0.55;
    }

    fn woodland(&mut self, day_fraction: f64, labor: f64) {
        self.standing_timber_kg += WOODLAND_HA * TIMBER_GROWTH_KG_PER_HA_DAY * day_fraction;
        let harvest =
            (TIMBER_HARVEST_KG_PER_DAY * day_fraction * labor).min(self.standing_timber_kg);
        self.standing_timber_kg -= harvest;
        self.stores.timber_kg += harvest;
    }

    fn quarry(&mut self, day_fraction: f64, labor: f64) {
        let cut = (GRANITE_CUT_KG_PER_DAY * day_fraction * labor).min(self.quarry_reserve_kg);
        self.quarry_reserve_kg -= cut;
        self.stores.granite_kg += cut;
    }

    fn manufacture(&mut self, day_fraction: f64, labor: f64) {
        let scale = day_fraction * labor;
        let bake_flour = (BAKE_FLOUR_KG_PER_DAY * scale).min(self.stores.flour_kg);
        let bake_water = bake_flour * 0.60;
        let salt_need = bake_flour * 0.02;
        let yeast_need = bake_flour * 0.01;
        let salt_free = (self.warehouse.salt_kg - SALT_KG_PER_WEEK).max(0.0) + self.stores.salt_kg;
        let yeast_free =
            (self.warehouse.yeast_kg - YEAST_KG_PER_WEEK).max(0.0) + self.stores.yeast_kg;
        if bake_flour > 0.0
            && self.stores.water_l >= bake_water
            && salt_free >= salt_need
            && yeast_free >= yeast_need
        {
            self.stores.flour_kg -= bake_flour;
            self.stores.water_l -= bake_water;
            take_above_reserve(
                &mut self.warehouse.salt_kg,
                &mut self.stores.salt_kg,
                salt_need,
                SALT_KG_PER_WEEK,
            );
            take_above_reserve(
                &mut self.warehouse.yeast_kg,
                &mut self.stores.yeast_kg,
                yeast_need,
                YEAST_KG_PER_WEEK,
            );
            self.stores.bread_kg += bake_flour * 1.40;
        }

        let fibre = (80.0 * scale).min(self.stores.fibre_kg);
        self.stores.fibre_kg -= fibre;
        self.stores.cloth_kg += fibre * 0.92;
        let cloth = (40.0 * scale).min(self.stores.cloth_kg);
        self.stores.cloth_kg -= cloth;
        self.stores.garment_kg += cloth * 0.875;

        let timber = (400.0 * scale).min(self.stores.timber_kg);
        self.stores.timber_kg -= timber;
        self.stores.plank_kg += timber * 0.85;

        let iron = (IRON_KG_PER_DAY * scale).min(self.warehouse.iron_kg);
        self.warehouse.iron_kg -= iron;
        self.stores.metal_kg += iron * METAL_PER_IRON;

        let rare = (RARE_EARTH_KG_PER_DAY * scale).min(self.warehouse.rare_earth_kg);
        let copper = (COPPER_KG_PER_DAY * scale).min(self.warehouse.copper_kg);
        self.warehouse.rare_earth_kg -= rare;
        self.warehouse.copper_kg -= copper;
        let metal_for_tools = (rare * 4.0 + copper * 0.5).min(self.stores.metal_kg);
        self.stores.metal_kg -= metal_for_tools;
        self.stores.tool_kg += metal_for_tools * 0.90;

        let medical_free = (self.warehouse.medical_kg - MEDICAL_KG_PER_WEEK).max(0.0);
        let medical = (MEDICAL_KG_PER_DAY * scale).min(medical_free);
        self.warehouse.medical_kg -= medical;
    }

    fn feed_islanders(&mut self, day_fraction: f64) {
        let living = f64::from(self.living);
        if living <= 0.0 {
            return;
        }
        let flour_need = living * FLOUR_KG_PER_PERSON_DAY * day_fraction;
        let veg_need = living * VEG_KG_PER_PERSON_DAY * day_fraction;
        let water_need = living * water_l_per_person_day() * day_fraction;
        let flour = self.stores.take(Good::FlourKg, flour_need);
        let veg = self.stores.take(Good::VegetablesKg, veg_need);
        let water = self.stores.take(Good::WaterL, water_need);
        for good in HOUSEHOLD_CONSUMABLES {
            let need = living * household_kg_per_person_day(good) * day_fraction;
            if let Some(stock) = self.warehouse.household_mut(good) {
                take_qty(stock, need);
            }
        }
        let food_share = if flour_need + veg_need <= 1e-9 {
            1.0
        } else {
            (flour + veg) / (flour_need + veg_need)
        };
        let water_share = if water_need <= 1e-9 {
            1.0
        } else {
            water / water_need
        };
        if food_share < 0.5 || water_share < 0.5 {
            self.starvation_remainder +=
                (1.0 - food_share.min(water_share)) * living * day_fraction * 0.02;
            let lost = self.starvation_remainder.floor() as u32;
            self.starvation_remainder -= f64::from(lost);
            self.living = self.living.saturating_sub(lost.min(self.living));
        }
    }

    /// Food and water the island can still offer the combined 20,000 people.
    pub fn combined_food_days(&self) -> f64 {
        self.stores.edible_kg()
            / (COMBINED_POPULATION as f64 * crate::support::FOOD_KG_PER_PERSON_DAY)
    }

    pub fn combined_water_days(&self) -> f64 {
        self.stores.water_l / (COMBINED_POPULATION as f64 * water_l_per_person_day())
    }
}

fn take_qty(stock: &mut f64, qty: f64) -> f64 {
    let taken = stock.max(0.0).min(qty);
    *stock -= taken;
    taken
}

fn take_salt_or_yeast(warehouse: &mut f64, stores: &mut f64, qty: f64) -> f64 {
    let from_warehouse = take_qty(warehouse, qty);
    from_warehouse + take_qty(stores, qty - from_warehouse)
}

fn take_above_reserve(warehouse: &mut f64, stores: &mut f64, qty: f64, reserve: f64) {
    let from_stores = take_qty(stores, qty);
    let remain = qty - from_stores;
    let available = (*warehouse - reserve).max(0.0);
    take_qty(warehouse, remain.min(available));
}

fn round6(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

/// Snapshot of the island for the viewer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IslandView {
    pub origin_x_m: f64,
    pub origin_y_m: f64,
    pub side_m: f64,
    pub population: u32,
    pub living: u32,
    pub stores: IslandStores,
    pub warehouse: WarehouseStocks,
    pub standing_timber_kg: f64,
    pub quarry_reserve_kg: f64,
}

impl Island {
    pub fn view(&self) -> IslandView {
        IslandView {
            origin_x_m: self.origin_x_m,
            origin_y_m: self.origin_y_m,
            side_m: self.side_m,
            population: self.population,
            living: self.living,
            stores: self.stores,
            warehouse: self.warehouse,
            standing_timber_kg: self.standing_timber_kg,
            quarry_reserve_kg: self.quarry_reserve_kg,
        }
    }
}

#[cfg(test)]
pub fn combined_daily_water_l() -> f64 {
    COMBINED_POPULATION as f64 * (crate::support::HOTEL_WATER_L_PER_PERSON_DAY + 3.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support::FOOD_FALLBACK_KG_PER_PERSON_DAY;

    /// Combined daily LNG burn used when the 90-day supply run draws ship tanks.
    const LNG_KG_PER_DAY: f64 = 67_000.0;

    #[test]
    fn island_is_ten_kilometres_square_and_twenty_five_away() {
        let island = Island::open();
        assert!((island.side_m - 10_000.0).abs() < 1e-9);
        assert!((island_distance_m() - 25_000.0).abs() < 1e-6);
        assert!((island.origin_x_m + island.side_m * 0.5 - island_center()[0]).abs() < 1e-6);
        assert!((island.origin_y_m + island.side_m * 0.5 - island_center()[1]).abs() < 1e-6);
        let area_km2 = (island.side_m / 1000.0) * (island.side_m / 1000.0);
        assert!((area_km2 - 100.0).abs() < 1e-9);
    }

    #[test]
    fn island_opens_with_ten_thousand_people() {
        let island = Island::open();
        assert_eq!(island.population, 10_000);
        assert_eq!(island.living, 10_000);
        assert_eq!(COMBINED_POPULATION, 20_000);
    }

    #[test]
    fn local_resources_cannot_make_iron_or_outrun_rain_and_trees() {
        let mut island = Island::open();
        let rain_before = island.stores.water_l;
        let timber_before = island.standing_timber_kg;
        let quarry_before = island.quarry_reserve_kg;
        island.tick_day();
        assert_eq!(island.iron_produced_kg, 0.0);
        assert!(island.warehouse.iron_kg < WarehouseStocks::opening().iron_kg);
        let rain = rainfall_catch_l_per_day();
        let island_drink = ISLAND_POPULATION as f64 * water_l_per_person_day();
        assert!(
            island.stores.water_l <= rain_before + rain + 1e-6,
            "cistern rose past one day of catchment"
        );
        assert!(
            island.stores.water_l + 1.0 >= rain_before + rain - island_drink - 20_000.0,
            "cistern fell further than island drinking and bakery water"
        );
        let growth = WOODLAND_HA * TIMBER_GROWTH_KG_PER_HA_DAY;
        assert!(island.standing_timber_kg <= timber_before + growth + 1e-6);
        assert!(island.standing_timber_kg + TIMBER_HARVEST_KG_PER_DAY + 1.0 >= timber_before);
        assert!(island.quarry_reserve_kg <= quarry_before);
        assert!(island.quarry_reserve_kg + GRANITE_CUT_KG_PER_DAY + 1.0 >= quarry_before);
        assert!(rain > combined_daily_water_l());
    }

    #[test]
    fn manufacturing_draws_warehouse_stocks_down() {
        let mut island = Island::open();
        let opening = island.warehouse;
        island.tick_day();
        assert!(island.warehouse.iron_kg < opening.iron_kg);
        assert!(island.warehouse.rare_earth_kg < opening.rare_earth_kg);
        assert!(island.warehouse.copper_kg < opening.copper_kg);
        assert!(island.warehouse.medical_kg < opening.medical_kg);
        let iron_drawn = opening.iron_kg - island.warehouse.iron_kg;
        assert!((iron_drawn - IRON_KG_PER_DAY).abs() < 1e-6);
        island.warehouse.iron_kg = 0.0;
        let metal_before = island.stores.metal_kg;
        island.tick_day();
        assert!(
            island.stores.metal_kg <= metal_before + 1e-6,
            "foundry made metal with an empty iron warehouse"
        );
        assert_eq!(island.warehouse.iron_kg, 0.0);
    }

    #[test]
    fn combined_twenty_thousand_are_supplied_for_ninety_days() {
        let mut island = Island::open();
        let opening_iron = island.warehouse.iron_kg;
        let opening_lng = island.warehouse.lng_kg;
        let ship_people = POPULATION as f64;
        let mut ship_food = ship_people * FOOD_FALLBACK_KG_PER_PERSON_DAY * 10.0;
        let mut ship_water = ship_people * water_l_per_person_day() * 10.0;
        let mut ship_lng = 614_000.0;
        for day in 1..=SUPPLY_PERIOD_DAYS {
            island.tick_day();
            ship_food -= ship_people * FOOD_FALLBACK_KG_PER_PERSON_DAY;
            ship_water -= ship_people * water_l_per_person_day();
            ship_lng -= LNG_KG_PER_DAY;
            if day % 7 == 0 {
                let ship_week = ship_people * FOOD_FALLBACK_KG_PER_PERSON_DAY * 7.0;
                let flour = island.take_for_tender(Good::FlourKg, ship_week * 0.5);
                let veg = island.take_for_tender(Good::VegetablesKg, ship_week * 0.5);
                ship_food += flour + veg;
                let water = island.take_for_tender(
                    Good::WaterL,
                    (ship_people * water_l_per_person_day() * 7.0 - ship_water).max(0.0),
                );
                ship_water += water;
                let lng = island.take_for_tender(Good::LngKg, (614_000.0 - ship_lng).max(0.0));
                ship_lng += lng;
            }
            assert!(
                island.living == island.population,
                "island population fell on day {day}"
            );
            assert!(
                island.stores.edible_kg() > 0.0,
                "island food ran out on day {day}"
            );
            assert!(
                island.stores.water_l > 0.0,
                "island water ran out on day {day}"
            );
            assert!(ship_food > 0.0, "ship food ran out on day {day}");
            assert!(ship_water > 0.0, "ship water ran out on day {day}");
            assert!(ship_lng > 0.0, "ship LNG ran out on day {day}");
        }
        assert!(island.warehouse.iron_kg > 0.0);
        assert!(island.warehouse.iron_kg < opening_iron);
        assert!(island.warehouse.rare_earth_kg > 0.0);
        assert!(island.warehouse.copper_kg > 0.0);
        assert!(island.warehouse.medical_kg > 0.0);
        assert!(island.warehouse.lng_kg > 0.0);
        assert!(island.warehouse.lng_kg < opening_lng);
        assert_eq!(island.iron_produced_kg, 0.0);
        let need = COMBINED_POPULATION as f64 * FOOD_FALLBACK_KG_PER_PERSON_DAY;
        let produced = GRAIN_HA * GRAIN_KG_PER_HA_DAY + VEGETABLE_HA * VEGETABLE_KG_PER_HA_DAY;
        assert!(
            produced > need,
            "daily production {produced} kg should cover {need} kg for 20,000 people"
        );
    }

    #[test]
    fn bakery_leaves_weekly_tender_salt_and_yeast() {
        let mut island = Island::open();
        for _ in 0..6 {
            island.tick_day();
        }
        let salt = island.take_for_tender(Good::SaltKg, SALT_KG_PER_WEEK);
        let yeast = island.take_for_tender(Good::YeastKg, YEAST_KG_PER_WEEK);
        assert!(
            (salt - SALT_KG_PER_WEEK).abs() < 1e-6,
            "tender salt {salt} kg after bakery draws"
        );
        assert!(
            (yeast - YEAST_KG_PER_WEEK).abs() < 1e-6,
            "tender yeast {yeast} kg after bakery draws"
        );
        assert_eq!(island.iron_produced_kg, 0.0);
        assert!(island.warehouse.salt_kg >= 0.0);
        assert!(island.stores.fish_kg.abs() < 1e-9);
    }

    #[test]
    fn medical_warehouse_covers_clinics_and_weekly_tender() {
        let mut island = Island::open();
        let opening = island.warehouse.medical_kg;
        let days = f64::from(WAREHOUSE_HORIZON_DAYS);
        let expected = MEDICAL_KG_PER_DAY * days + MEDICAL_KG_PER_WEEK * (days / 7.0);
        assert!((opening - expected).abs() < 1e-6);
        for day in 1..=WAREHOUSE_HORIZON_DAYS {
            island.tick_day();
            if day % 7 == 0 {
                let taken = island.take_for_tender(Good::MedicalKg, MEDICAL_KG_PER_WEEK);
                assert!(
                    (taken - MEDICAL_KG_PER_WEEK).abs() < 1e-6,
                    "medical tender short on day {day}: {taken}"
                );
            }
        }
        assert!(island.warehouse.medical_kg >= -1e-6);
        assert!(island.warehouse.medical_kg < opening);
    }

    #[test]
    fn starvation_rounding_does_not_kill_an_islander_every_minute() {
        let mut island = Island::open();
        island.stores.flour_kg = 0.0;
        island.stores.vegetables_kg = 0.0;
        island.stores.bread_kg = 0.0;
        island.stores.fish_kg = 0.0;
        island.feed_islanders(1.0 / 1440.0);
        assert_eq!(island.living, island.population);
        for _ in 0..20 {
            island.feed_islanders(1.0 / 1440.0);
        }
        assert!(island.living < island.population);
        assert!(
            island.population - island.living < 20,
            "lost {} islanders in 21 starved minutes",
            island.population - island.living
        );
    }

    #[test]
    fn local_land_does_not_land_fish_or_pan_salt() {
        let mut island = Island::open();
        let salt = island.stock(Good::SaltKg);
        let yeast = island.stock(Good::YeastKg);
        island.tick_day();
        assert!(island.stores.fish_kg.abs() < 1e-9);
        assert!(island.stock(Good::SaltKg) <= salt + 1e-6);
        assert!(island.stock(Good::YeastKg) <= yeast + 1e-6);
    }
}
