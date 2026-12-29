//! Midgard mutual-credit books. Seeded from the live ship world.

use anyhow::Context;
use serde::Serialize;
use serde_json::Value;
use sim::{florida_civil_day, scarcity_mj, Department, World, HYDRO_CYCLE_DAYS};
use sqlx::{PgPool, Postgres, Transaction};

const CREW_CREDIT_LIMIT_MJ: &str = "500";
const CREW_POSITIVE_CAP_MJ: &str = "5000";
const DEPARTMENT_CREDIT_LIMIT_MJ: &str = "50000";
const DEPARTMENT_POSITIVE_CAP_MJ: &str = "200000";
const SHIP_CREDIT_LIMIT_MJ: &str = "250000";
const SHIP_POSITIVE_CAP_MJ: &str = "1000000";
const DAILY_PREMIUM_MJ: &str = "12";

/// Create parties, accounts, and opening inventory if the books are empty.
pub async fn ensure_seeded(pool: &PgPool, world: &World) -> anyhow::Result<()> {
    let seeded: Option<(i64,)> = sqlx::query_as("SELECT COUNT(*) FROM midgard.party")
        .fetch_optional(pool)
        .await
        .context("read midgard.party; apply server/migrations/0006_midgard.sql as schema_admin if the schema is missing")?;
    if seeded.is_some_and(|(count,)| count > 0) {
        return Ok(());
    }

    let mut tx = pool.begin().await?;
    seed_books(&mut tx, world).await?;
    tx.commit().await?;
    tracing::info!(
        "Seeded midgard books for {} crew at unix {}",
        world.crew.len(),
        world.last_tick_unix
    );
    Ok(())
}

/// Keep Midgard locations, inventory rooms, and crew berths aligned with the live ship.
/// A layout change regenerates rooms; the books stay, and this rewrite follows the new ids.
pub async fn sync_world(pool: &PgPool, world: &World) -> anyhow::Result<()> {
    let seeded: Option<(i64,)> = sqlx::query_as("SELECT COUNT(*) FROM midgard.party")
        .fetch_optional(pool)
        .await
        .context("read midgard.party")?;
    if seeded.is_none_or(|(count,)| count <= 0) {
        return Ok(());
    }

    let mut tx = pool.begin().await?;
    for room in &world.rooms {
        sqlx::query(
            "INSERT INTO midgard.location (room_id, kind, name, deck)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (room_id) DO UPDATE
               SET kind = EXCLUDED.kind,
                   name = EXCLUDED.name,
                   deck = EXCLUDED.deck",
        )
        .bind(room.id as i32)
        .bind(enum_str(&room.kind))
        .bind(&room.name)
        .bind(i16::from(room.deck))
        .execute(&mut *tx)
        .await?;
    }

    let live_ids: Vec<i32> = world.rooms.iter().map(|room| room.id as i32).collect();
    sqlx::query("DELETE FROM midgard.inventory_balance WHERE NOT (room_id = ANY($1))")
        .bind(&live_ids)
        .execute(&mut *tx)
        .await?;
    sync_plots(&mut tx, world).await?;
    sqlx::query(
        "UPDATE midgard.shipment
         SET from_room_id = NULL
         WHERE from_room_id IS NOT NULL AND NOT (from_room_id = ANY($1))",
    )
    .bind(&live_ids)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE midgard.shipment
         SET to_room_id = NULL
         WHERE to_room_id IS NOT NULL AND NOT (to_room_id = ANY($1))",
    )
    .bind(&live_ids)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM midgard.location WHERE NOT (room_id = ANY($1))")
        .bind(&live_ids)
        .execute(&mut *tx)
        .await?;

    sqlx::query("DELETE FROM midgard.inventory_balance")
        .execute(&mut *tx)
        .await?;
    for stock in &world.stocks {
        if stock.qty <= 0.0 {
            continue;
        }
        let good = enum_str(&stock.good);
        let price: Option<(String,)> =
            sqlx::query_as("SELECT mj_per_unit::text FROM midgard.price WHERE good = $1")
                .bind(&good)
                .fetch_optional(&mut *tx)
                .await?;
        let Some((price,)) = price else {
            continue;
        };
        let mj_per_unit: f64 = price.parse().unwrap_or(0.0);
        let valued = ((stock.qty * mj_per_unit) * 1_000_000.0).round() / 1_000_000.0;
        sqlx::query(
            "INSERT INTO midgard.inventory_balance (room_id, good, qty, valued_mj, updated_at_unix)
             VALUES ($1, $2, $3, $4::numeric, $5)",
        )
        .bind(stock.room_id as i32)
        .bind(&good)
        .bind(stock.qty)
        .bind(format!("{valued:.6}"))
        .bind(world.last_tick_unix)
        .execute(&mut *tx)
        .await?;
    }

    for crew in &world.crew {
        sqlx::query(
            "UPDATE midgard.relationship
             SET room_id = $1, station_id = $2
             WHERE kind = 'employed_by'
               AND from_party_id = (SELECT id FROM midgard.party WHERE crew_id = $3)",
        )
        .bind(crew.room_id as i32)
        .bind(crew.station_id.map(|id| id as i32))
        .bind(crew.id as i32)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE midgard.relationship
             SET room_id = $1
             WHERE kind = 'berthed_in'
               AND from_party_id = (SELECT id FROM midgard.party WHERE crew_id = $2)",
        )
        .bind(crew.berth_id as i32)
        .bind(crew.id as i32)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    Ok(())
}

/// Hydro plots keep their cycles, but the room ids follow the live Central Park beds.
async fn sync_plots(tx: &mut Transaction<'_, Postgres>, world: &World) -> anyhow::Result<()> {
    let hydro_id: Option<(i32,)> = sqlx::query_as(
        "SELECT id FROM midgard.party WHERE kind = 'department' AND department = 'hydroponics'",
    )
    .fetch_optional(&mut **tx)
    .await?;
    let Some((hydro_id,)) = hydro_id else {
        return Ok(());
    };

    let existing: Vec<(i32, f64, Option<i32>)> = sqlx::query_as(
        "SELECT room_id, area_m2, steward_party_id FROM midgard.plot ORDER BY room_id",
    )
    .fetch_all(&mut **tx)
    .await?;

    for (index, (room_id, area_m2, steward)) in existing.iter().enumerate() {
        let temp_id = -1 - index as i32;
        sqlx::query(
            "INSERT INTO midgard.location (room_id, kind, name, deck)
             VALUES ($1, 'hydroponics', 'Central Park', 8)",
        )
        .bind(temp_id)
        .execute(&mut **tx)
        .await?;
        sqlx::query(
            "INSERT INTO midgard.plot (room_id, area_m2, steward_party_id)
             VALUES ($1, $2, $3)",
        )
        .bind(temp_id)
        .bind(area_m2)
        .bind(steward)
        .execute(&mut **tx)
        .await?;
        sqlx::query("UPDATE midgard.crop_cycle SET room_id = $1 WHERE room_id = $2")
            .bind(temp_id)
            .bind(room_id)
            .execute(&mut **tx)
            .await?;
        sqlx::query("DELETE FROM midgard.plot WHERE room_id = $1")
            .bind(room_id)
            .execute(&mut **tx)
            .await?;
    }

    let live: Vec<(i32, f64, f64)> = world
        .crops
        .iter()
        .map(|crop| (crop.room_id as i32, crop.area_m2, crop.progress_days))
        .collect();
    let temps: Vec<(i32,)> =
        sqlx::query_as("SELECT room_id FROM midgard.plot WHERE room_id < 0 ORDER BY room_id DESC")
            .fetch_all(&mut **tx)
            .await?;

    for (index, (room_id, area_m2, progress_days)) in live.iter().enumerate() {
        if let Some((temp_id,)) = temps.get(index) {
            sqlx::query(
                "INSERT INTO midgard.plot (room_id, area_m2, steward_party_id)
                 VALUES ($1, $2, $3)",
            )
            .bind(room_id)
            .bind(area_m2)
            .bind(hydro_id)
            .execute(&mut **tx)
            .await?;
            sqlx::query("UPDATE midgard.crop_cycle SET room_id = $1 WHERE room_id = $2")
                .bind(room_id)
                .bind(temp_id)
                .execute(&mut **tx)
                .await?;
            sqlx::query("DELETE FROM midgard.plot WHERE room_id = $1")
                .bind(temp_id)
                .execute(&mut **tx)
                .await?;
            sqlx::query("DELETE FROM midgard.location WHERE room_id = $1")
                .bind(temp_id)
                .execute(&mut **tx)
                .await?;
            sqlx::query(
                "UPDATE midgard.crop_cycle
                 SET progress_days = $1, status = $2
                 WHERE room_id = $3 AND harvested_at_unix IS NULL",
            )
            .bind(progress_days)
            .bind(crop_cycle_status(*progress_days))
            .bind(room_id)
            .execute(&mut **tx)
            .await?;
        } else {
            sqlx::query(
                "INSERT INTO midgard.plot (room_id, area_m2, steward_party_id)
                 VALUES ($1, $2, $3)",
            )
            .bind(room_id)
            .bind(area_m2)
            .bind(hydro_id)
            .execute(&mut **tx)
            .await?;
            sqlx::query(
                "INSERT INTO midgard.crop_cycle (room_id, started_at_unix, progress_days, status)
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(room_id)
            .bind(world.last_tick_unix)
            .bind(progress_days)
            .bind(crop_cycle_status(*progress_days))
            .execute(&mut **tx)
            .await?;
        }
    }

    for (temp_id,) in temps.iter().skip(live.len()) {
        sqlx::query(
            "DELETE FROM midgard.field_input
             WHERE cycle_id IN (SELECT id FROM midgard.crop_cycle WHERE room_id = $1)",
        )
        .bind(temp_id)
        .execute(&mut **tx)
        .await?;
        sqlx::query(
            "DELETE FROM midgard.harvest
             WHERE cycle_id IN (SELECT id FROM midgard.crop_cycle WHERE room_id = $1)",
        )
        .bind(temp_id)
        .execute(&mut **tx)
        .await?;
        sqlx::query("DELETE FROM midgard.crop_cycle WHERE room_id = $1")
            .bind(temp_id)
            .execute(&mut **tx)
            .await?;
        sqlx::query("DELETE FROM midgard.plot WHERE room_id = $1")
            .bind(temp_id)
            .execute(&mut **tx)
            .await?;
        sqlx::query("DELETE FROM midgard.location WHERE room_id = $1")
            .bind(temp_id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

async fn seed_books(tx: &mut Transaction<'_, Postgres>, world: &World) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE midgard.books
         SET opened_at_unix = $1, last_posted_unix = $1, updated_at = NOW()
         WHERE id = 1",
    )
    .bind(world.last_tick_unix)
    .execute(&mut **tx)
    .await?;

    let ship_id = insert_party(tx, "ship", None, None, "Time Helm", world.last_tick_unix).await?;
    open_party_accounts(
        tx,
        ship_id,
        "ship",
        SHIP_CREDIT_LIMIT_MJ,
        SHIP_POSITIVE_CAP_MJ,
        world.last_tick_unix,
    )
    .await?;

    let mut department_ids = Vec::new();
    for department in departments() {
        let name = department.label();
        let id = insert_party(
            tx,
            "department",
            None,
            Some(enum_str(&department)),
            name,
            world.last_tick_unix,
        )
        .await?;
        open_party_accounts(
            tx,
            id,
            "department",
            DEPARTMENT_CREDIT_LIMIT_MJ,
            DEPARTMENT_POSITIVE_CAP_MJ,
            world.last_tick_unix,
        )
        .await?;
        insert_relationship(
            tx,
            RelationshipDraft {
                from_party_id: id,
                to_party_id: ship_id,
                kind: "member_of",
                room_id: None,
                station_id: None,
                started_at_unix: world.last_tick_unix,
                detail: Some("department belongs to the ship"),
            },
        )
        .await?;
        department_ids.push((department, id));
    }

    let clinic_id = department_ids
        .iter()
        .find(|(department, _)| *department == Department::Clinic)
        .map(|(_, id)| *id)
        .context("clinic department party")?;
    let hydro_id = department_ids
        .iter()
        .find(|(department, _)| *department == Department::Hydroponics)
        .map(|(_, id)| *id)
        .context("hydroponics department party")?;

    for crew in &world.crew {
        let party_id = insert_party(
            tx,
            "crew",
            Some(crew.id as i32),
            Some(enum_str(&crew.department)),
            &crew.name,
            world.last_tick_unix,
        )
        .await?;
        open_party_accounts(
            tx,
            party_id,
            "crew",
            CREW_CREDIT_LIMIT_MJ,
            CREW_POSITIVE_CAP_MJ,
            world.last_tick_unix,
        )
        .await?;
        let department_id = department_ids
            .iter()
            .find(|(department, _)| *department == crew.department)
            .map(|(_, id)| *id)
            .context("crew department party")?;
        insert_relationship(
            tx,
            RelationshipDraft {
                from_party_id: party_id,
                to_party_id: department_id,
                kind: "employed_by",
                room_id: Some(crew.room_id as i32),
                station_id: crew.station_id.map(|id| id as i32),
                started_at_unix: world.last_tick_unix,
                detail: Some("watch employment"),
            },
        )
        .await?;
        insert_relationship(
            tx,
            RelationshipDraft {
                from_party_id: party_id,
                to_party_id: ship_id,
                kind: "berthed_in",
                room_id: Some(crew.berth_id as i32),
                station_id: None,
                started_at_unix: world.last_tick_unix,
                detail: Some("assigned berth"),
            },
        )
        .await?;
        insert_relationship(
            tx,
            RelationshipDraft {
                from_party_id: party_id,
                to_party_id: clinic_id,
                kind: "clinic_panel",
                room_id: None,
                station_id: None,
                started_at_unix: world.last_tick_unix,
                detail: Some("ship clinic panel"),
            },
        )
        .await?;
        sqlx::query(
            "INSERT INTO midgard.policy (
                member_party_id, insurer_party_id, premium_mj_per_day, deductible_mj, opened_at_unix
             ) VALUES ($1, $2, $3::numeric, 0, $4)",
        )
        .bind(party_id)
        .bind(clinic_id)
        .bind(DAILY_PREMIUM_MJ)
        .bind(world.last_tick_unix)
        .execute(&mut **tx)
        .await?;
        let policy_id: (i32,) = sqlx::query_as(
            "SELECT id FROM midgard.policy WHERE member_party_id = $1 AND insurer_party_id = $2",
        )
        .bind(party_id)
        .bind(clinic_id)
        .fetch_one(&mut **tx)
        .await?;
        sqlx::query(
            "INSERT INTO midgard.coverage (policy_id, service, covered_fraction)
             VALUES ($1, 'clinic_treatment', 1.0)",
        )
        .bind(policy_id.0)
        .execute(&mut **tx)
        .await?;
    }

    for room in &world.rooms {
        sqlx::query(
            "INSERT INTO midgard.location (room_id, kind, name, deck)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(room.id as i32)
        .bind(enum_str(&room.kind))
        .bind(&room.name)
        .bind(i16::from(room.deck))
        .execute(&mut **tx)
        .await?;
    }

    for crop in &world.crops {
        sqlx::query(
            "INSERT INTO midgard.plot (room_id, area_m2, steward_party_id)
             VALUES ($1, $2, $3)",
        )
        .bind(crop.room_id as i32)
        .bind(crop.area_m2)
        .bind(hydro_id)
        .execute(&mut **tx)
        .await?;
        sqlx::query(
            "INSERT INTO midgard.crop_cycle (room_id, started_at_unix, progress_days, status)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(crop.room_id as i32)
        .bind(world.last_tick_unix)
        .bind(crop.progress_days)
        .bind(crop_cycle_status(crop.progress_days))
        .execute(&mut **tx)
        .await?;
    }

    post_opening_inventory(tx, world, ship_id).await?;
    Ok(())
}

/// Revalue live stocks at scarcity MJ prices and post closed-day LNG burn once.
/// Mutual-credit wallets stay untouched: department credit lines cannot carry a full payroll.
/// Returns true when the unposted burn should be cleared: a journal was written, or that
/// burn already posted earlier the same Florida day and the saved world still holds it.
pub async fn post_process_flows(pool: &PgPool, world: &World) -> anyhow::Result<bool> {
    let books: Option<(i64,)> = sqlx::query_as("SELECT COUNT(*) FROM midgard.party")
        .fetch_optional(pool)
        .await?;
    if books.is_none_or(|(count,)| count == 0) {
        return Ok(false);
    }
    let last_posted: (Option<i64>,) =
        sqlx::query_as("SELECT last_posted_unix FROM midgard.books WHERE id = 1")
            .fetch_one(pool)
            .await?;
    if last_posted.0 == Some(world.last_tick_unix) {
        // This minute already posted. A leftover unposted burn means the journal
        // committed and the later world save did not clear it.
        if world.support.lng_burn_unposted_kg > 1e-9 {
            let mut tx = pool.begin().await?;
            clear_unposted_lng_burn(&mut tx).await?;
            tx.commit().await?;
            return Ok(true);
        }
        return Ok(false);
    }

    let mut tx = pool.begin().await?;
    let ship_id: (i32,) = sqlx::query_as("SELECT id FROM midgard.party WHERE kind = 'ship'")
        .fetch_one(&mut *tx)
        .await?;
    revalue_inventory(&mut tx, world).await?;
    let posted_energy = post_energy_burn(&mut tx, world, ship_id.0, last_posted.0).await?;
    let clear_unposted = posted_energy || already_posted_unposted_burn(world, last_posted.0);
    if clear_unposted {
        clear_unposted_lng_burn(&mut tx).await?;
    }
    sqlx::query(
        "UPDATE midgard.books
         SET last_posted_unix = $1, updated_at = NOW()
         WHERE id = 1",
    )
    .bind(world.last_tick_unix)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(clear_unposted)
}

/// A crash after the journal commit can leave the saved world holding a burn
/// that already posted. Later minutes of the same Florida day clear that
/// remainder so the next midnight cannot add a new day onto kilograms already
/// journaled.
fn already_posted_unposted_burn(world: &World, last_posted_unix: Option<i64>) -> bool {
    world.support.lng_burn_unposted_kg > 1e-9
        && last_posted_unix
            .is_some_and(|unix| florida_civil_day(unix) == florida_civil_day(world.last_tick_unix))
}

async fn clear_unposted_lng_burn(tx: &mut Transaction<'_, Postgres>) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE world_meta
         SET support_json = jsonb_set(
                COALESCE(NULLIF(support_json, ''), '{}')::jsonb,
                '{lng_burn_unposted_kg}',
                '0'::jsonb
             )::text,
             updated_at = NOW()
         WHERE id = 1",
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn revalue_inventory(
    tx: &mut Transaction<'_, Postgres>,
    world: &World,
) -> anyhow::Result<()> {
    let scarcity = world.support.scarcity_index.max(1.0);
    sqlx::query("DELETE FROM midgard.inventory_balance")
        .execute(&mut **tx)
        .await?;
    for stock in &world.stocks {
        if stock.qty <= 0.0 {
            continue;
        }
        let good = enum_str(&stock.good);
        let price: Option<(String,)> =
            sqlx::query_as("SELECT mj_per_unit::text FROM midgard.price WHERE good = $1")
                .bind(&good)
                .fetch_optional(&mut **tx)
                .await?;
        let Some((price,)) = price else {
            continue;
        };
        let catalog = price.parse::<f64>().unwrap_or(0.0);
        let valued = ((stock.qty * catalog * scarcity) * 1_000_000.0).round() / 1_000_000.0;
        sqlx::query(
            "INSERT INTO midgard.inventory_balance (room_id, good, qty, valued_mj, updated_at_unix)
             VALUES ($1, $2, $3, $4::numeric, $5)
             ON CONFLICT (room_id, good) DO UPDATE
               SET qty = EXCLUDED.qty,
                   valued_mj = EXCLUDED.valued_mj,
                   updated_at_unix = EXCLUDED.updated_at_unix",
        )
        .bind(stock.room_id as i32)
        .bind(&good)
        .bind(stock.qty)
        .bind(format!("{valued:.6}"))
        .bind(world.last_tick_unix)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn post_energy_burn(
    tx: &mut Transaction<'_, Postgres>,
    world: &World,
    ship_id: i32,
    last_posted_unix: Option<i64>,
) -> anyhow::Result<bool> {
    let today = florida_civil_day(world.last_tick_unix);
    if last_posted_unix.is_some_and(|unix| florida_civil_day(unix) == today) {
        return Ok(false);
    }
    let burned = if world.support.lng_burn_unposted_kg > 1e-9 {
        world.support.lng_burn_unposted_kg
    } else {
        world.support.lng_burned_yesterday_kg
    };
    if burned <= 1e-9 {
        return Ok(false);
    }
    let mj = ((burned * scarcity_mj(sim::Good::LngKg, world.support.scarcity_index.max(1.0)))
        * 1_000_000.0)
        .round()
        / 1_000_000.0;
    if mj <= 0.0 {
        return Ok(false);
    }
    // Opening inventory capitalized every stock, including LNG, in 1200.
    let inventory_id = account_id(tx, ship_id, "1200").await?;
    let energy_id = account_id(tx, ship_id, "5300").await?;
    let journal_id: (i64,) = sqlx::query_as(
        "INSERT INTO midgard.journal (posted_at_unix, kind, memo, source_kind)
         VALUES ($1, 'energy', $2, 'world')
         RETURNING id",
    )
    .bind(world.last_tick_unix)
    .bind(format!(
        "LNG burn {burned:.3} kg at scarcity {:.3}; labor {:.2} h",
        world.support.scarcity_index.max(1.0),
        world.support.labor_hours_yesterday
    ))
    .fetch_one(&mut **tx)
    .await?;
    insert_line(
        tx,
        JournalLineDraft {
            journal_id: journal_id.0,
            account_id: energy_id,
            debit_mj: Some(mj),
            credit_mj: None,
            qty: Some(burned),
            good: Some("lng_kg"),
            room_id: None,
            memo: "hotel LNG burn",
        },
    )
    .await?;
    insert_line(
        tx,
        JournalLineDraft {
            journal_id: journal_id.0,
            account_id: inventory_id,
            debit_mj: None,
            credit_mj: Some(mj),
            qty: Some(burned),
            good: Some("lng_kg"),
            room_id: None,
            memo: "inventory LNG",
        },
    )
    .await?;
    Ok(true)
}

async fn post_opening_inventory(
    tx: &mut Transaction<'_, Postgres>,
    world: &World,
    ship_id: i32,
) -> anyhow::Result<()> {
    let inventory_id = account_id(tx, ship_id, "1200").await?;
    let endowment_id = account_id(tx, ship_id, "3100").await?;
    let journal_id: (i64,) = sqlx::query_as(
        "INSERT INTO midgard.journal (posted_at_unix, kind, memo, source_kind)
         VALUES ($1, 'opening', 'Opening ship inventory at catalog MJ prices', 'world')
         RETURNING id",
    )
    .bind(world.last_tick_unix)
    .fetch_one(&mut **tx)
    .await?;

    let mut total = 0.0;
    for stock in &world.stocks {
        if stock.qty <= 0.0 {
            continue;
        }
        let good = enum_str(&stock.good);
        let price: Option<(String,)> =
            sqlx::query_as("SELECT mj_per_unit::text FROM midgard.price WHERE good = $1")
                .bind(&good)
                .fetch_optional(&mut **tx)
                .await?;
        let Some((price,)) = price else {
            continue;
        };
        let mj_per_unit: f64 = price.parse().unwrap_or(0.0);
        let valued = ((stock.qty * mj_per_unit) * 1_000_000.0).round() / 1_000_000.0;
        sqlx::query(
            "INSERT INTO midgard.inventory_balance (room_id, good, qty, valued_mj, updated_at_unix)
             VALUES ($1, $2, $3, $4::numeric, $5)
             ON CONFLICT (room_id, good) DO UPDATE
               SET qty = EXCLUDED.qty,
                   valued_mj = EXCLUDED.valued_mj,
                   updated_at_unix = EXCLUDED.updated_at_unix",
        )
        .bind(stock.room_id as i32)
        .bind(&good)
        .bind(stock.qty)
        .bind(format!("{valued:.6}"))
        .bind(world.last_tick_unix)
        .execute(&mut **tx)
        .await?;
        if valued > 0.0 {
            insert_line(
                tx,
                JournalLineDraft {
                    journal_id: journal_id.0,
                    account_id: inventory_id,
                    debit_mj: Some(valued),
                    credit_mj: None,
                    qty: Some(stock.qty),
                    good: Some(&good),
                    room_id: Some(stock.room_id as i32),
                    memo: "opening stock",
                },
            )
            .await?;
            total += valued;
        }
    }

    if total > 0.0 {
        insert_line(
            tx,
            JournalLineDraft {
                journal_id: journal_id.0,
                account_id: endowment_id,
                debit_mj: None,
                credit_mj: Some(total),
                qty: None,
                good: None,
                room_id: None,
                memo: "opening endowment",
            },
        )
        .await?;
    } else {
        sqlx::query("DELETE FROM midgard.journal WHERE id = $1")
            .bind(journal_id.0)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

async fn insert_party(
    tx: &mut Transaction<'_, Postgres>,
    kind: &str,
    crew_id: Option<i32>,
    department: Option<String>,
    name: &str,
    opened_at_unix: i64,
) -> anyhow::Result<i32> {
    let row: (i32,) = sqlx::query_as(
        "INSERT INTO midgard.party (kind, crew_id, department, name, opened_at_unix)
         VALUES ($1, $2, $3, $4, $5)
         RETURNING id",
    )
    .bind(kind)
    .bind(crew_id)
    .bind(department)
    .bind(name)
    .bind(opened_at_unix)
    .fetch_one(&mut **tx)
    .await?;
    Ok(row.0)
}

async fn open_party_accounts(
    tx: &mut Transaction<'_, Postgres>,
    party_id: i32,
    kind: &str,
    credit_limit_mj: &str,
    positive_cap_mj: &str,
    opened_at_unix: i64,
) -> anyhow::Result<()> {
    let current = insert_account(
        tx,
        party_id,
        "1000",
        "Mutual credit current",
        "mutual_credit",
        "debit",
    )
    .await?;
    sqlx::query(
        "INSERT INTO midgard.credit_facility (
            account_id, credit_limit_mj, positive_cap_mj, opened_at_unix
         ) VALUES ($1, $2::numeric, $3::numeric, $4)",
    )
    .bind(current)
    .bind(credit_limit_mj)
    .bind(positive_cap_mj)
    .bind(opened_at_unix)
    .execute(&mut **tx)
    .await?;
    match kind {
        "ship" => {
            insert_account(tx, party_id, "1200", "Inventory", "asset", "debit").await?;
            insert_account(tx, party_id, "1400", "Fuel stores", "asset", "debit").await?;
            insert_account(
                tx,
                party_id,
                "2200",
                "Insurance reserve",
                "liability",
                "credit",
            )
            .await?;
            insert_account(tx, party_id, "3100", "Endowment", "equity", "credit").await?;
            insert_account(tx, party_id, "5300", "Energy expense", "expense", "debit").await?;
        }
        "department" => {
            insert_account(tx, party_id, "1200", "Inventory", "asset", "debit").await?;
            insert_account(
                tx,
                party_id,
                "4000",
                "Operating revenue",
                "revenue",
                "credit",
            )
            .await?;
            insert_account(tx, party_id, "5100", "Cost of goods", "expense", "debit").await?;
            insert_account(tx, party_id, "5200", "Wage expense", "expense", "debit").await?;
        }
        _ => {
            insert_account(tx, party_id, "4100", "Wage income", "revenue", "credit").await?;
            insert_account(tx, party_id, "5400", "Living expense", "expense", "debit").await?;
        }
    }
    Ok(())
}

async fn insert_account(
    tx: &mut Transaction<'_, Postgres>,
    party_id: i32,
    code: &str,
    name: &str,
    class: &str,
    normal_balance: &str,
) -> anyhow::Result<i32> {
    let row: (i32,) = sqlx::query_as(
        "INSERT INTO midgard.account (party_id, code, name, class, normal_balance)
         VALUES ($1, $2, $3, $4, $5)
         RETURNING id",
    )
    .bind(party_id)
    .bind(code)
    .bind(name)
    .bind(class)
    .bind(normal_balance)
    .fetch_one(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO midgard.account_balance (account_id, balance_mj)
         VALUES ($1, 0)
         ON CONFLICT (account_id) DO NOTHING",
    )
    .bind(row.0)
    .execute(&mut **tx)
    .await?;
    Ok(row.0)
}

async fn account_id(
    tx: &mut Transaction<'_, Postgres>,
    party_id: i32,
    code: &str,
) -> anyhow::Result<i32> {
    let row: (i32,) =
        sqlx::query_as("SELECT id FROM midgard.account WHERE party_id = $1 AND code = $2")
            .bind(party_id)
            .bind(code)
            .fetch_one(&mut **tx)
            .await?;
    Ok(row.0)
}

struct RelationshipDraft<'a> {
    from_party_id: i32,
    to_party_id: i32,
    kind: &'a str,
    room_id: Option<i32>,
    station_id: Option<i32>,
    started_at_unix: i64,
    detail: Option<&'a str>,
}

struct JournalLineDraft<'a> {
    journal_id: i64,
    account_id: i32,
    debit_mj: Option<f64>,
    credit_mj: Option<f64>,
    qty: Option<f64>,
    good: Option<&'a str>,
    room_id: Option<i32>,
    memo: &'a str,
}

async fn insert_relationship(
    tx: &mut Transaction<'_, Postgres>,
    draft: RelationshipDraft<'_>,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO midgard.relationship (
            from_party_id, to_party_id, kind, room_id, station_id, started_at_unix, detail
         ) VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(draft.from_party_id)
    .bind(draft.to_party_id)
    .bind(draft.kind)
    .bind(draft.room_id)
    .bind(draft.station_id)
    .bind(draft.started_at_unix)
    .bind(draft.detail)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn insert_line(
    tx: &mut Transaction<'_, Postgres>,
    draft: JournalLineDraft<'_>,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO midgard.journal_line (
            journal_id, account_id, debit_mj, credit_mj, qty, good, room_id, memo
         ) VALUES ($1, $2, $3::numeric, $4::numeric, $5, $6, $7, $8)",
    )
    .bind(draft.journal_id)
    .bind(draft.account_id)
    .bind(format!("{:.6}", draft.debit_mj.unwrap_or(0.0)))
    .bind(format!("{:.6}", draft.credit_mj.unwrap_or(0.0)))
    .bind(draft.qty)
    .bind(draft.good)
    .bind(draft.room_id)
    .bind(draft.memo)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn departments() -> [Department; 15] {
    [
        Department::Engineering,
        Department::Water,
        Department::Waste,
        Department::Galley,
        Department::Bakery,
        Department::Service,
        Department::Hydroponics,
        Department::Fishing,
        Department::Clinic,
        Department::Carpentry,
        Department::Metalwork,
        Department::Sewing,
        Department::Laundry,
        Department::Bridge,
        Department::Relief,
    ]
}

fn crop_cycle_status(progress_days: f64) -> &'static str {
    if progress_days + 1e-12 >= HYDRO_CYCLE_DAYS {
        "waiting_nutrients"
    } else {
        "growing"
    }
}

fn enum_str<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value).expect("enum") {
        Value::String(text) => text,
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{create_pool, migrate, WORLD_SEED};
    use sim::World;

    #[test]
    fn department_seed_list_covers_every_department() {
        assert_eq!(departments().len(), 15);
        assert!(departments().contains(&Department::Clinic));
        assert!(departments().contains(&Department::Relief));
    }

    #[test]
    fn crop_cycle_status_marks_a_finished_plot_waiting() {
        assert_eq!(crop_cycle_status(0.0), "growing");
        assert_eq!(crop_cycle_status(HYDRO_CYCLE_DAYS - 0.01), "growing");
        assert_eq!(crop_cycle_status(HYDRO_CYCLE_DAYS), "waiting_nutrients");
    }

    #[tokio::test]
    async fn seeded_books_open_zero_sum_mutual_credit() {
        dotenv::dotenv().ok();
        let Ok(database_url) = std::env::var("DATABASE_URL") else {
            return;
        };
        let pool = create_pool(&database_url).await.expect("pool");
        migrate(&pool).await.expect("migrate");
        let parties_before: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM midgard.party")
            .fetch_one(&pool)
            .await
            .expect("party count before");

        let mut tx = pool.begin().await.expect("begin");
        sqlx::query(
            "TRUNCATE midgard.timesheet, midgard.production_line, midgard.production_order,
                      midgard.harvest, midgard.field_input, midgard.crop_cycle, midgard.plot,
                      midgard.shipment_line, midgard.shipment, midgard.inventory_balance,
                      midgard.location, midgard.claim, midgard.encounter, midgard.premium,
                      midgard.coverage, midgard.policy, midgard.transfer, midgard.journal_line,
                      midgard.journal, midgard.account_balance, midgard.credit_facility,
                      midgard.account, midgard.relationship, midgard.party
             RESTART IDENTITY CASCADE",
        )
        .execute(&mut *tx)
        .await
        .expect("clear midgard books");
        let mut world = World::generate(WORLD_SEED, 1_700_000_000).expect("world");
        let waiting_room = world.crops.first().map(|crop| crop.room_id as i32);
        if let Some(crop) = world.crops.first_mut() {
            crop.progress_days = HYDRO_CYCLE_DAYS;
        }
        seed_books(&mut tx, &world).await.expect("seed");
        sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
            .execute(&mut *tx)
            .await
            .expect("constraints");

        let parties: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM midgard.party")
            .fetch_one(&mut *tx)
            .await
            .expect("party count");
        assert_eq!(parties.0, 1 + 15 + world.crew.len() as i64);

        let credit: (bool,) = sqlx::query_as(
            "SELECT COALESCE(SUM(b.balance_mj), 0) = 0
             FROM midgard.account_balance b
             JOIN midgard.account a ON a.id = b.account_id
             WHERE a.class = 'mutual_credit'",
        )
        .fetch_one(&mut *tx)
        .await
        .expect("mutual credit sum");
        assert!(credit.0);

        let unit: (String, String) =
            sqlx::query_as("SELECT unit, usd_cents_per_mj::text FROM midgard.books WHERE id = 1")
                .fetch_one(&mut *tx)
                .await
                .expect("books");
        assert_eq!(unit, ("MJ".to_string(), "4.000000".to_string()));

        if let Some(room_id) = waiting_room {
            let status: (String,) =
                sqlx::query_as("SELECT status FROM midgard.crop_cycle WHERE room_id = $1")
                    .bind(room_id)
                    .fetch_one(&mut *tx)
                    .await
                    .expect("crop status");
            assert_eq!(status.0, "waiting_nutrients");
        }

        tx.rollback().await.expect("rollback");

        let parties_after: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM midgard.party")
            .fetch_one(&pool)
            .await
            .expect("party count after");
        assert_eq!(parties_after, parties_before);
    }

    #[tokio::test]
    async fn sync_world_remaps_hydro_plots_onto_live_rooms() {
        dotenv::dotenv().ok();
        let Ok(database_url) = std::env::var("DATABASE_URL") else {
            return;
        };
        let pool = create_pool(&database_url).await.expect("pool");
        migrate(&pool).await.expect("migrate");
        crate::midgard::ensure_seeded(
            &pool,
            &World::generate(WORLD_SEED, 1_700_000_000).expect("world"),
        )
        .await
        .expect("seed");

        let world = World::generate(WORLD_SEED, 1_700_000_000).expect("world");
        let live_ids: Vec<i32> = world.crops.iter().map(|crop| crop.room_id as i32).collect();
        assert!(!live_ids.is_empty());

        let stale_id = world.rooms.last().expect("room").id as i32 + 50;
        sqlx::query(
            "INSERT INTO midgard.location (room_id, kind, name, deck)
             VALUES ($1, 'hydroponics', 'Central Park', 8)
             ON CONFLICT (room_id) DO NOTHING",
        )
        .bind(stale_id)
        .execute(&pool)
        .await
        .expect("stale location");
        let first_plot: (i32, f64, Option<i32>) = sqlx::query_as(
            "SELECT room_id, area_m2, steward_party_id FROM midgard.plot ORDER BY room_id LIMIT 1",
        )
        .fetch_one(&pool)
        .await
        .expect("plot");
        sqlx::query(
            "INSERT INTO midgard.plot (room_id, area_m2, steward_party_id)
             VALUES ($1, $2, $3)",
        )
        .bind(stale_id)
        .bind(first_plot.1)
        .bind(first_plot.2)
        .execute(&pool)
        .await
        .expect("stale plot");
        sqlx::query("UPDATE midgard.crop_cycle SET room_id = $1 WHERE room_id = $2")
            .bind(stale_id)
            .bind(first_plot.0)
            .execute(&pool)
            .await
            .expect("move cycle");
        sqlx::query("DELETE FROM midgard.plot WHERE room_id = $1")
            .bind(first_plot.0)
            .execute(&pool)
            .await
            .expect("drop old plot");

        crate::midgard::sync_world(&pool, &world)
            .await
            .expect("sync");

        let plots: Vec<(i32,)> =
            sqlx::query_as("SELECT room_id FROM midgard.plot ORDER BY room_id")
                .fetch_all(&pool)
                .await
                .expect("plots");
        let plot_ids: Vec<i32> = plots.into_iter().map(|(id,)| id).collect();
        let mut expected = live_ids.clone();
        expected.sort_unstable();
        assert_eq!(plot_ids, expected);

        let stale_left: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM midgard.location WHERE room_id = $1")
                .bind(stale_id)
                .fetch_one(&pool)
                .await
                .expect("stale location count");
        assert_eq!(stale_left.0, 0);

        let hydro_names: Vec<(String,)> = sqlx::query_as(
            "SELECT l.name FROM midgard.plot p
             JOIN midgard.location l ON l.room_id = p.room_id
             ORDER BY p.room_id",
        )
        .fetch_all(&pool)
        .await
        .expect("plot names");
        assert!(hydro_names.iter().all(|(name,)| name == "Central Park"));
    }
}
