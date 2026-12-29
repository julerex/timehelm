//! Ship process rates that sit on the existing minute step.
//!
//! Stocks, heat, waste, labor, and workshop wear follow these quantities.
//! The weekly tender and the island supply rules stay outside this module.

use crate::kinds::Good;
use crate::recipes::RecipeId;
use crate::support::{water_l_per_person_day, FOOD_KG_PER_PERSON_DAY, LNG_KG_PER_KWH};

/// Cabin air the HVAC plant holds when it is fully served, degrees Celsius.
pub const CABIN_SETPOINT_C: f64 = 22.0;
/// Florida outdoor air used when HVAC cannot reject heat, degrees Celsius.
pub const OUTDOOR_AIR_C: f64 = 29.0;
/// Heat one living person adds to cabin air, kilowatts.
pub const PERSON_HEAT_KW: f64 = 0.10;
/// Heat one online engine set rejects into the machinery spaces, kilowatts.
pub const ENGINE_HEAT_KW: f64 = 40.0;
/// Station-keeping load on the pods and bow thrusters, kilowatts.
pub const STATION_KEEPING_KW: f64 = 400.0;
/// Share of LNG tank contents that boils off in a day, even with the plant idle.
pub const LNG_BOILOFF_PER_DAY: f64 = 0.0005;
/// Fresh-water tank capacity, litres. Opening stores sit under this cap.
pub const WATER_STORE_CAP_L: f64 = 5_000_000.0;
/// Wastewater the holding tanks keep before overflow is a sanitary casualty, litres.
pub const WASTEWATER_HOLD_L: f64 = 4_000_000.0;
/// Tools below this stock slow workshop batches, kilograms.
pub const TOOL_SHORT_KG: f64 = 5.0;
/// Tools worn by one finished workshop batch, kilograms.
pub const TOOL_WEAR_KG: f64 = 0.02;
/// Tools consumed across one 30-minute engine repair, kilograms.
pub const ENGINE_REPAIR_TOOLS_KG: f64 = 0.40;
/// Metal consumed across one 30-minute engine repair, kilograms.
pub const ENGINE_REPAIR_METAL_KG: f64 = 0.80;
/// Crop progress lost after this many unirrigated days.
pub const CROP_STRESS_DAYS: f64 = 2.0;
/// Meal spoilage outside a working cold store, fraction per day.
pub const MEAL_SPOIL: f64 = 0.04;
/// Bread spoilage outside a working cold store, fraction per day.
pub const BREAD_SPOIL: f64 = 0.03;
/// Fish spoilage outside a working cold store, fraction per day.
pub const FISH_SPOIL: f64 = 0.03;
/// Vegetable spoilage outside a working cold store, fraction per day.
pub const VEG_SPOIL: f64 = 0.02;
/// Midgard catalog: LNG lower heating value, megajoules per kilogram.
pub const LNG_MJ_PER_KG: f64 = 50.0;
/// Midgard catalog: one kilowatt-hour is 3.6 MJ.
pub const KWH_TO_MJ: f64 = 3.6;

/// Catalog megajoules for one unit of a tracked good. Environmental goods are 0.
pub fn catalog_mj(good: Good) -> f64 {
    match good {
        Good::FlourKg => 15.0,
        Good::WaterL => 0.0126,
        Good::SaltKg => 0.5,
        Good::YeastKg => 15.0,
        Good::BreadKg => 11.0,
        Good::VegetablesKg => 1.5,
        Good::FishKg => 5.5,
        Good::MealKg => 8.0,
        Good::FibreKg => 8.0,
        Good::ClothKg => 20.0,
        Good::GarmentKg => 25.0,
        Good::TimberKg => 18.0,
        Good::PlankKg => 20.0,
        Good::MetalKg => 25.0,
        Good::ScrapKg => 8.0,
        Good::ToolKg => 40.0,
        Good::MedicalKg => 80.0,
        Good::NutrientKg => 10.0,
        Good::CompostKg => 2.0,
        Good::LngKg => LNG_MJ_PER_KG,
        Good::WastewaterL => 0.005,
        Good::IronKg => 20.0,
        Good::RareEarthKg => 80.0,
        Good::CopperKg => 30.0,
        Good::GraniteKg => 1.0,
        Good::SeawaterL | Good::BrineL | Good::WaterVaporKg | Good::ProcessLossKg => 0.0,
    }
}

/// Scarcity multiplier. 1 when food, water, and LNG cover the hotel; higher when they do not.
pub fn scarcity_index(food_days: f64, water_days: f64, lng_days: f64) -> f64 {
    let food = (3.0 / food_days.max(0.1)).clamp(1.0, 3.0);
    let water = (2.0 / water_days.max(0.1)).clamp(1.0, 3.0);
    let fuel = (3.0 / lng_days.max(0.1)).clamp(1.0, 3.0);
    food.max(water).max(fuel)
}

/// Scarcity price in megajoules. Catalog price times the current scarcity index.
pub fn scarcity_mj(good: Good, scarcity: f64) -> f64 {
    catalog_mj(good) * scarcity.max(1.0)
}

/// Days of LNG left at the published hotel burn, plus station keeping.
pub fn lng_days(lng_kg: f64, living: usize) -> f64 {
    let hotel_kw = 420.0 + 1.2 * living as f64 + 160.0 + 0.35 * living as f64 + 45.0 + 18.0 + 55.0;
    let daily_kwh = (hotel_kw + STATION_KEEPING_KW) * 24.0;
    let daily_kg = daily_kwh * LNG_KG_PER_KWH;
    lng_kg / daily_kg.max(1.0)
}

pub fn food_days(edible_kg: f64, people: usize) -> f64 {
    edible_kg / (people.max(1) as f64 * FOOD_KG_PER_PERSON_DAY)
}

pub fn water_days(water_l: f64, people: usize) -> f64 {
    water_l / (people.max(1) as f64 * water_l_per_person_day())
}

/// Cabin temperature after one minute of HVAC service.
pub fn next_cabin_temp_c(
    current_c: f64,
    hvac_fraction: f64,
    living: usize,
    engines_online: usize,
) -> f64 {
    let heat_kw = PERSON_HEAT_KW * living as f64 + ENGINE_HEAT_KW * engines_online as f64;
    let served = hvac_fraction.clamp(0.0, 1.0);
    let pull = (CABIN_SETPOINT_C - current_c) * 0.08 * served;
    let rise = (1.0 - served) * (0.015 + heat_kw / 80_000.0);
    let outdoor = (OUTDOOR_AIR_C - current_c) * 0.01 * (1.0 - served);
    (current_c + pull + rise + outdoor).clamp(16.0, 36.0)
}

/// Work and walk slower when cabin air leaves the comfort band.
pub fn heat_factor(cabin_temp_c: f64) -> f64 {
    if !(18.0..=27.0).contains(&cabin_temp_c) {
        0.85
    } else {
        1.0
    }
}

/// Extra fatigue per minute on watch when cabin air is hot or cold.
pub fn heat_fatigue(cabin_temp_c: f64) -> f64 {
    if !(18.0..=27.0).contains(&cabin_temp_c) {
        0.5 / 480.0
    } else {
        0.0
    }
}

pub fn spoil_fraction(good: Good) -> f64 {
    match good {
        Good::MealKg => MEAL_SPOIL,
        Good::BreadKg => BREAD_SPOIL,
        Good::FishKg => FISH_SPOIL,
        Good::VegetablesKg => VEG_SPOIL,
        _ => 0.0,
    }
}

pub fn workshop_wears_tools(recipe_id: RecipeId) -> bool {
    matches!(
        recipe_id,
        RecipeId::SpinCloth
            | RecipeId::SewGarment
            | RecipeId::SawPlanks
            | RecipeId::RepairTools
            | RecipeId::RecycleMetal
            | RecipeId::ForgeFitting
            | RecipeId::WashClothes
    )
}

pub fn tool_rate(tools_kg: f64, recipe_id: RecipeId) -> f64 {
    if workshop_wears_tools(recipe_id) && tools_kg + 1e-9 < TOOL_SHORT_KG {
        0.5
    } else {
        1.0
    }
}

pub fn harvest_yield_factor(stress_days: f64) -> f64 {
    let stress = (stress_days / CROP_STRESS_DAYS).clamp(0.0, 1.0);
    1.0 - 0.30 * stress
}

pub fn sanitary_casualty(wastewater_l: f64, cabin_temp_c: f64) -> bool {
    wastewater_l > WASTEWATER_HOLD_L || cabin_temp_c > 29.0
}

/// Deterministic illness: about one living person in 500 each minute while sanitation is broken.
pub fn illness_due(seed: u64, minute: u64, crew_id: u32) -> bool {
    mix(seed, minute, u64::from(crew_id).wrapping_add(0x51_11)).is_multiple_of(500)
}

pub fn hotel_quality_process(base: f64, wastewater_l: f64, cabin_temp_c: f64) -> f64 {
    let waste = if wastewater_l > WASTEWATER_HOLD_L {
        0.7
    } else {
        1.0
    };
    let heat = if !(18.0..=27.0).contains(&cabin_temp_c) {
        0.8
    } else {
        1.0
    };
    (base * waste * heat).clamp(0.0, 1.0)
}

pub fn hotel_sewage_l(drawn_l: f64) -> f64 {
    drawn_l
}

/// Drinking allowance that returns as wastewater, litres.
pub const DRINK_SEWAGE_L: f64 = 0.12;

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

    #[test]
    fn scarcity_rises_when_food_or_water_days_are_short() {
        let sound = scarcity_index(10.0, 4.0, 8.0);
        let hungry = scarcity_index(0.5, 4.0, 8.0);
        let dry = scarcity_index(10.0, 0.4, 8.0);
        assert!((sound - 1.0).abs() < 1e-9);
        assert!(hungry > sound);
        assert!(dry > sound);
        assert!(scarcity_mj(Good::FlourKg, hungry) > catalog_mj(Good::FlourKg));
    }

    #[test]
    fn hvac_holds_the_setpoint_and_a_short_bus_warms_the_cabins() {
        let held = next_cabin_temp_c(22.0, 1.0, 10_000, 4);
        let warmed = next_cabin_temp_c(22.0, 0.0, 10_000, 4);
        assert!((held - 22.0).abs() < 0.05);
        assert!(warmed > held);
    }

    #[test]
    fn stressed_crops_yield_less_than_a_watered_plot() {
        assert!((harvest_yield_factor(0.0) - 1.0).abs() < 1e-9);
        assert!(harvest_yield_factor(2.0) < 0.71);
    }

    #[test]
    fn hotel_quality_process_does_not_raise_a_short_emergency_day() {
        let base = 0.25 * 0.25 * 0.5;
        let held = hotel_quality_process(base, 0.0, 22.0);
        assert!((held - base).abs() < 1e-12);
        let cut = hotel_quality_process(base, 4_000_001.0, 29.5);
        assert!(cut < held);
        assert!(cut < 0.15);
    }
}
