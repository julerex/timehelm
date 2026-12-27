//! Hotel cash, prices, wages, and the weekly provisioning tender.
//!
//! The material stocks stay the ship economy. Cash pays for the weekly tender
//! and for crew wages, and passenger fares plus onboard spend refill it.
//! Short food, water, or hotel power cuts that spend. The tender is the
//! provisioning event: every Florida Monday at 08:00 it lands food and the
//! other finite hotel goods. Hydroponics, fishing, bakery, and the galley
//! stay a supplement.

use serde::{Deserialize, Serialize};

use crate::florida::{
    florida_civil_day, florida_minute_of_day, florida_week_monday, florida_weekday_monday0,
    CREW_COUNT, POPULATION,
};
use crate::kinds::Good;
use crate::support::{FOOD_FALLBACK_KG_PER_PERSON_DAY, LNG_ENDOWMENT_KG};

/// Opening hotel account, dollars. Covers several weeks of tender invoices.
pub const OPENING_CASH_USD: f64 = 8_000_000.0;
/// Daily fare credited for each living passenger.
pub const PASSENGER_FARE_USD: f64 = 150.0;
/// Daily onboard spend per living passenger when food, water, and power are sound.
pub const ONBOARD_SPEND_USD: f64 = 70.0;
/// Daily wage for each of the named working crew.
pub const CREW_WAGE_USD: f64 = 140.0;
/// Florida Monday minute when the tender comes alongside.
pub const TENDER_MINUTE: u32 = 8 * 60;
/// Share of the fallback diet that staffed hydroponics and fishing still cover.
pub const FOOD_SUPPLEMENT_FRACTION: f64 = 0.20;
/// LNG the tender bunkers when the tanks have room, kilograms.
/// A staffed week burns about 452 t. 520 t covers that week with a margin
/// and still fits in the 614 t tanks.
pub const WEEKLY_LNG_KG: f64 = 520_000.0;

const VEG_KG_PER_PERSON_DAY: f64 = 0.40;
const FISH_KG_PER_PERSON_DAY: f64 = 0.25;
const FLOUR_KG_PER_PERSON_DAY: f64 = 0.30;
pub const SALT_KG_PER_WEEK: f64 = 400.0;
pub const YEAST_KG_PER_WEEK: f64 = 200.0;
pub const MEDICAL_KG_PER_WEEK: f64 = 50.0;
const FIBRE_KG_PER_WEEK: f64 = 80.0;

/// Wholesale price in dollars per kilogram or litre.
pub fn unit_price_usd(good: Good) -> f64 {
    match good {
        Good::FlourKg => 0.55,
        Good::WaterL => 0.002,
        Good::SaltKg => 0.40,
        Good::YeastKg => 6.00,
        Good::BreadKg => 3.50,
        Good::VegetablesKg => 2.20,
        Good::FishKg => 8.00,
        Good::MealKg => 6.50,
        Good::FibreKg => 2.00,
        Good::ClothKg => 4.00,
        Good::GarmentKg => 12.00,
        Good::TimberKg => 0.80,
        Good::PlankKg => 1.10,
        Good::MetalKg => 1.50,
        Good::ScrapKg => 0.20,
        Good::ToolKg => 8.00,
        Good::MedicalKg => 80.00,
        Good::NutrientKg => 1.40,
        Good::CompostKg => 0.05,
        Good::SeawaterL
        | Good::BrineL
        | Good::WaterVaporKg
        | Good::WastewaterL
        | Good::ProcessLossKg => 0.0,
        Good::LngKg => 0.70,
        Good::IronKg => 0.45,
        Good::RareEarthKg => 40.00,
        Good::CopperKg => 8.00,
        Good::GraniteKg => 0.08,
    }
}

/// One weekly tender line: a good, the kilograms ordered, and the room kind that receives it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TenderLine {
    pub good: Good,
    pub qty: f64,
}

/// Weekly timber the island sawmill can spare, kilograms.
pub const WEEKLY_TIMBER_KG: f64 = 1_500.0;
/// Weekly metal the island foundry can spare after warehouse iron, kilograms.
pub const WEEKLY_METAL_KG: f64 = 800.0;

/// Weekly order sized for [`POPULATION`] people and seven days.
/// The Monday boat loads these goods from the island, not from an outside market.
/// Fish stays off this order: the island has no fishery, and the ship lands its own catch.
pub fn weekly_tender_order() -> [TenderLine; 9] {
    let people = POPULATION as f64;
    [
        TenderLine {
            good: Good::VegetablesKg,
            qty: people * VEG_KG_PER_PERSON_DAY * 7.0,
        },
        TenderLine {
            good: Good::FlourKg,
            qty: people * FLOUR_KG_PER_PERSON_DAY * 7.0,
        },
        TenderLine {
            good: Good::SaltKg,
            qty: SALT_KG_PER_WEEK,
        },
        TenderLine {
            good: Good::YeastKg,
            qty: YEAST_KG_PER_WEEK,
        },
        TenderLine {
            good: Good::MedicalKg,
            qty: MEDICAL_KG_PER_WEEK,
        },
        TenderLine {
            good: Good::FibreKg,
            qty: FIBRE_KG_PER_WEEK,
        },
        TenderLine {
            good: Good::LngKg,
            qty: WEEKLY_LNG_KG,
        },
        TenderLine {
            good: Good::TimberKg,
            qty: WEEKLY_TIMBER_KG,
        },
        TenderLine {
            good: Good::MetalKg,
            qty: WEEKLY_METAL_KG,
        },
    ]
}

pub fn tender_invoice_usd(order: &[TenderLine]) -> f64 {
    order
        .iter()
        .map(|line| line.qty * unit_price_usd(line.good))
        .sum()
}

/// True at Florida Monday 08:00.
pub fn is_tender_arrival(unix: i64) -> bool {
    florida_weekday_monday0(unix) == 0 && florida_minute_of_day(unix) == TENDER_MINUTE
}

/// Week already counted as provisioned when a world opens. Monday before 08:00
/// still expects that morning's tender.
fn opening_tender_week(unix: i64) -> i64 {
    let week = florida_week_monday(unix);
    if florida_weekday_monday0(unix) == 0 && florida_minute_of_day(unix) < TENDER_MINUTE {
        week - 7
    } else {
        week
    }
}

/// Days from `unix` until the next Monday 08:00 Florida, or 0 while that minute is current.
pub fn days_until_tender(unix: i64) -> f64 {
    if is_tender_arrival(unix) {
        return 0.0;
    }
    let weekday = florida_weekday_monday0(unix);
    let minute = florida_minute_of_day(unix);
    let mut days_ahead = if weekday == 0 && minute < TENDER_MINUTE {
        0
    } else {
        7 - weekday
    };
    if weekday == 0 && minute >= TENDER_MINUTE {
        days_ahead = 7;
    }
    let minutes = i64::from(days_ahead) * 1440 + i64::from(TENDER_MINUTE) - i64::from(minute);
    minutes as f64 / 1440.0
}

/// Hotel service factor in 0.25..=1. Food, water, and emergency power each cut spend.
pub fn hotel_quality(food_days: f64, water_days: f64, emergency_online: bool) -> f64 {
    let food = (food_days / 3.0).clamp(0.25, 1.0);
    let water = (water_days / 2.0).clamp(0.25, 1.0);
    let power = if emergency_online { 0.5 } else { 1.0 };
    food * water * power
}

/// Daily passenger revenue after hotel quality. Wages are separate.
pub fn daily_revenue_usd(living_passengers: usize, quality: f64) -> f64 {
    let passengers = living_passengers as f64;
    passengers * PASSENGER_FARE_USD + passengers * ONBOARD_SPEND_USD * quality.clamp(0.0, 1.0)
}

pub fn daily_wages_usd(living_crew: usize) -> f64 {
    living_crew.min(CREW_COUNT) as f64 * CREW_WAGE_USD
}

/// Opening food stores cover about ten days of the fallback diet, not several weeks.
pub fn opening_food_kg() -> OpeningFood {
    let people = POPULATION as f64;
    OpeningFood {
        flour: people * FLOUR_KG_PER_PERSON_DAY * 10.0,
        vegetables: people * VEG_KG_PER_PERSON_DAY * 10.0,
        fish: people * FISH_KG_PER_PERSON_DAY * 10.0,
        bread: 5_000.0,
        meals: 8_000.0,
        salt: 600.0,
        yeast: 300.0,
        medical: 80.0,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct OpeningFood {
    pub flour: f64,
    pub vegetables: f64,
    pub fish: f64,
    pub bread: f64,
    pub meals: f64,
    pub salt: f64,
    pub yeast: f64,
    pub medical: f64,
}

/// Supplement target used by [`crate::support::food_plant_scale`].
pub fn supplement_kg_per_day() -> f64 {
    POPULATION as f64 * FOOD_FALLBACK_KG_PER_PERSON_DAY * FOOD_SUPPLEMENT_FRACTION
}

pub fn lng_room_kg(current_lng: f64) -> f64 {
    (LNG_ENDOWMENT_KG - current_lng).max(0.0)
}

/// Persisted hotel account. A save from before this field hydrates as not ready.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HotelEconomy {
    pub cash_usd: f64,
    pub last_tender_week: i64,
    pub last_payroll_day: i64,
    #[serde(default)]
    pub ready: bool,
}

impl Default for HotelEconomy {
    fn default() -> Self {
        Self {
            cash_usd: 0.0,
            last_tender_week: 0,
            last_payroll_day: 0,
            ready: false,
        }
    }
}

impl HotelEconomy {
    pub fn open(unix: i64) -> Self {
        Self {
            cash_usd: OPENING_CASH_USD,
            last_tender_week: opening_tender_week(unix),
            last_payroll_day: florida_civil_day(unix),
            ready: true,
        }
    }

    pub fn hydrate(&mut self, unix: i64) {
        if self.ready {
            return;
        }
        *self = Self::open(unix);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::florida::unix_at_florida_minute;

    #[test]
    fn tender_arrives_monday_morning_florida_time() {
        let monday = unix_at_florida_minute(2026, 12, 28, TENDER_MINUTE).expect("monday 08:00");
        let before = unix_at_florida_minute(2026, 12, 28, TENDER_MINUTE - 1).expect("07:59");
        let tuesday = unix_at_florida_minute(2026, 12, 29, TENDER_MINUTE).expect("tuesday 08:00");
        assert!(is_tender_arrival(monday));
        assert!(!is_tender_arrival(before));
        assert!(!is_tender_arrival(tuesday));
        assert_eq!(florida_weekday_monday0(monday), 0);
        assert!((days_until_tender(monday) - 0.0).abs() < 1e-9);
        assert!(days_until_tender(before) < 0.01);
        assert!(days_until_tender(tuesday) > 5.0);
    }

    #[test]
    fn weekly_order_is_sized_for_ten_thousand() {
        let order = weekly_tender_order();
        let veg = order
            .iter()
            .find(|line| line.good == Good::VegetablesKg)
            .unwrap()
            .qty;
        let flour = order
            .iter()
            .find(|line| line.good == Good::FlourKg)
            .unwrap()
            .qty;
        assert!((veg - 28_000.0).abs() < 1e-9);
        assert!((flour - 21_000.0).abs() < 1e-9);
        assert!(
            order.iter().all(|line| line.good != Good::FishKg),
            "Monday tender must not order island fish"
        );
        assert!(tender_invoice_usd(&order) > 100_000.0);
        let lng = order
            .iter()
            .find(|line| line.good == Good::LngKg)
            .unwrap()
            .qty;
        assert!(
            lng > 452_000.0,
            "weekly LNG {lng} kg should cover a staffed week"
        );
        assert!(lng <= LNG_ENDOWMENT_KG);
        let food_kg = veg + flour;
        let week_need = POPULATION as f64 * FOOD_FALLBACK_KG_PER_PERSON_DAY * 7.0;
        assert!(
            food_kg > week_need * (1.0 - FOOD_SUPPLEMENT_FRACTION),
            "tender food {food_kg} kg should cover the week after the supplement"
        );
    }

    #[test]
    fn low_food_and_emergency_power_cut_hotel_quality() {
        let sound = hotel_quality(10.0, 4.0, false);
        let hungry = hotel_quality(0.5, 4.0, false);
        let dark = hotel_quality(10.0, 4.0, true);
        assert!((sound - 1.0).abs() < 1e-9);
        assert!(hungry < sound);
        assert!(dark < sound);
        let passengers = POPULATION - CREW_COUNT;
        assert!(daily_revenue_usd(passengers, hungry) < daily_revenue_usd(passengers, sound));
    }
}
