//! PostgreSQL pool, migrations, and the ship-world repository.

use anyhow::Context;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use sim::{
    Activity, CrewMember, Crop, Deck, Department, Door, DoorClass, Good, HotelEconomy, Island, Job,
    PowerReport, RecipeId, Room, Skill, Station, Stock, SupportPlant, World,
};
use sqlx::{postgres::PgPoolOptions, PgPool, Postgres, Transaction};
use std::time::{Duration, Instant};

pub async fn create_pool(database_url: &str) -> anyhow::Result<PgPool> {
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(Duration::from_secs(5))
        .connect(database_url)
        .await?;
    Ok(pool)
}

pub async fn migrate(pool: &PgPool) -> anyhow::Result<()> {
    let migrator = sqlx::migrate!("./migrations");
    let expected: Vec<(i64, &[u8])> = migrator
        .migrations
        .iter()
        .map(|migration| (migration.version, migration.checksum.as_ref()))
        .collect();
    match classify_migration_history(read_migration_history(pool).await?.as_deref(), &expected) {
        MigrationHistory::Current => {
            tracing::info!("SQL migrations already applied");
            Ok(())
        }
        MigrationHistory::Diverged(detail) => {
            anyhow::bail!("SQL migration history does not match this server: {detail}")
        }
        MigrationHistory::Missing | MigrationHistory::Pending => {
            apply_migrations(&migrator, pool).await
        }
    }
}

async fn read_migration_history(pool: &PgPool) -> anyhow::Result<Option<Vec<MigrationRow>>> {
    match sqlx::query_as::<_, MigrationRow>(
        "SELECT version, checksum, success FROM _sqlx_migrations ORDER BY version",
    )
    .fetch_all(pool)
    .await
    {
        Ok(rows) => Ok(Some(rows)),
        Err(error) if is_postgres_code(&error, "42P01") => Ok(None),
        Err(error) => Err(error).context("read migration history"),
    }
}

async fn apply_migrations(migrator: &sqlx::migrate::Migrator, pool: &PgPool) -> anyhow::Result<()> {
    match migrator.run(pool).await {
        Ok(()) => Ok(()),
        Err(error) if is_postgres_code(&error, "42501") => {
            anyhow::bail!(
                "apply sql migrations: this database user cannot change the schema. Apply server/migrations as schema_admin from an operator machine, then restart"
            )
        }
        Err(error) => Err(error).context("apply sql migrations"),
    }
}

fn is_postgres_code(error: &(dyn std::error::Error + 'static), code: &str) -> bool {
    let mut current = Some(error);
    while let Some(err) = current {
        if let Some(sqlx_error) = err.downcast_ref::<sqlx::Error>() {
            if sqlx_error
                .as_database_error()
                .and_then(|db| db.code())
                .is_some_and(|db_code| db_code == code)
            {
                return true;
            }
        }
        current = err.source();
    }
    false
}

#[derive(Debug, PartialEq, Eq)]
enum MigrationHistory {
    Missing,
    Current,
    Pending,
    Diverged(String),
}

#[derive(sqlx::FromRow)]
struct MigrationRow {
    version: i64,
    checksum: Vec<u8>,
    success: bool,
}

fn classify_migration_history(
    recorded: Option<&[MigrationRow]>,
    expected: &[(i64, &[u8])],
) -> MigrationHistory {
    let Some(recorded) = recorded else {
        return MigrationHistory::Missing;
    };

    if let Some(failed) = recorded.iter().find(|row| !row.success) {
        return MigrationHistory::Diverged(format!(
            "migration {} is recorded as failed",
            failed.version
        ));
    }

    for row in recorded {
        match expected.iter().find(|(version, _)| *version == row.version) {
            Some((_, checksum)) if *checksum == row.checksum.as_slice() => {}
            Some(_) => {
                return MigrationHistory::Diverged(format!(
                    "migration {} checksum does not match this server",
                    row.version
                ));
            }
            None => {
                return MigrationHistory::Diverged(format!(
                    "migration {} is recorded but is not in this server",
                    row.version
                ));
            }
        }
    }

    if expected.iter().all(|(version, _)| {
        recorded
            .iter()
            .any(|row| row.version == *version && row.success)
    }) {
        MigrationHistory::Current
    } else {
        MigrationHistory::Pending
    }
}

/// Load the singleton world. `Ok(None)` means the schema is empty and should be seeded.
pub async fn load_world(pool: &PgPool) -> anyhow::Result<Option<World>> {
    let meta = sqlx::query_as::<_, MetaRow>(
        "SELECT seed, last_tick_unix, solar_kw, next_job_id, power_json, support_json, economy_json, island_json FROM world_meta WHERE id = 1",
    )
    .fetch_optional(pool)
    .await?;
    let Some(meta) = meta else {
        return Ok(None);
    };

    let decks = sqlx::query_as::<_, DeckRow>("SELECT index, name FROM decks ORDER BY index")
        .fetch_all(pool)
        .await?;
    let rooms = sqlx::query_as::<_, RoomRow>(
        "SELECT id, deck, kind, name, polygon::text FROM rooms ORDER BY id",
    )
    .fetch_all(pool)
    .await?;
    let doors =
        sqlx::query_as::<_, DoorRow>("SELECT id, from_room, to_room, class FROM doors ORDER BY id")
            .fetch_all(pool)
            .await?;
    let stations =
        sqlx::query_as::<_, StationRow>("SELECT id, room_id, recipe FROM stations ORDER BY id")
            .fetch_all(pool)
            .await?;
    let crew = sqlx::query_as::<_, CrewRow>(
        "SELECT id, name, department, skill, room_id, x, y, deck, hunger, thirst, fatigue, health,
                activity, berth_id, station_id, watch_offset_min, companionship
         FROM crew ORDER BY id",
    )
    .fetch_all(pool)
    .await?;
    let stocks = sqlx::query_as::<_, StockRow>(
        "SELECT room_id, good, qty FROM stocks ORDER BY room_id, good",
    )
    .fetch_all(pool)
    .await?;
    let jobs = sqlx::query_as::<_, JobRow>(
        "SELECT id, station_id, recipe, elapsed_seconds FROM jobs ORDER BY id",
    )
    .fetch_all(pool)
    .await?;
    let crops = sqlx::query_as::<_, CropRow>(
        "SELECT room_id, progress_days, area_m2 FROM crops ORDER BY room_id",
    )
    .fetch_all(pool)
    .await?;

    decode_world(StoredWorld {
        meta,
        decks,
        rooms,
        doors,
        stations,
        crew,
        stocks,
        jobs,
        crops,
    })
    .map(Some)
}

pub async fn save_world(pool: &PgPool, world: &World) -> anyhow::Result<()> {
    let stored = encode_world(world);
    let started = Instant::now();
    let mut tx = pool.begin().await?;
    upsert_decks(&mut tx, &stored.decks).await?;
    upsert_rooms(&mut tx, &stored.rooms).await?;
    upsert_stations(&mut tx, &stored.stations).await?;
    upsert_doors(&mut tx, &stored.doors).await?;
    upsert_crew(&mut tx, &stored.crew).await?;
    upsert_stocks(&mut tx, &stored.stocks).await?;
    upsert_jobs(&mut tx, &stored.jobs).await?;
    upsert_crops(&mut tx, &stored.crops).await?;
    prune_missing_rows(&mut tx, &stored).await?;
    sqlx::query(
        "INSERT INTO world_meta (id, seed, last_tick_unix, solar_kw, next_job_id, power_json, support_json, economy_json, island_json)
         VALUES (1, $1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (id) DO UPDATE SET
            seed = EXCLUDED.seed,
            last_tick_unix = EXCLUDED.last_tick_unix,
            solar_kw = EXCLUDED.solar_kw,
            next_job_id = EXCLUDED.next_job_id,
            power_json = EXCLUDED.power_json,
            support_json = EXCLUDED.support_json,
            economy_json = EXCLUDED.economy_json,
            island_json = EXCLUDED.island_json,
            updated_at = NOW()
         WHERE (world_meta.seed, world_meta.last_tick_unix, world_meta.solar_kw, world_meta.next_job_id,
                world_meta.power_json, world_meta.support_json, world_meta.economy_json, world_meta.island_json)
           IS DISTINCT FROM (EXCLUDED.seed, EXCLUDED.last_tick_unix, EXCLUDED.solar_kw, EXCLUDED.next_job_id,
                EXCLUDED.power_json, EXCLUDED.support_json, EXCLUDED.economy_json, EXCLUDED.island_json)",
    )
    .bind(stored.meta.seed)
    .bind(stored.meta.last_tick_unix)
    .bind(stored.meta.solar_kw)
    .bind(stored.meta.next_job_id)
    .bind(&stored.meta.power_json)
    .bind(&stored.meta.support_json)
    .bind(&stored.meta.economy_json)
    .bind(&stored.meta.island_json)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    tracing::info!(
        "Saved the ship world in {} ms ({} rooms, {} doors)",
        started.elapsed().as_millis(),
        stored.rooms.len(),
        stored.doors.len()
    );
    Ok(())
}

async fn prune_missing_rows(
    tx: &mut Transaction<'_, Postgres>,
    stored: &StoredWorld,
) -> anyhow::Result<()> {
    let job_ids: Vec<i32> = stored.jobs.iter().map(|job| job.id).collect();
    sqlx::query("DELETE FROM jobs WHERE NOT (id = ANY($1::int[]))")
        .bind(&job_ids)
        .execute(&mut **tx)
        .await?;

    let stock_rooms: Vec<i32> = stored.stocks.iter().map(|stock| stock.room_id).collect();
    let stock_goods: Vec<&str> = stored
        .stocks
        .iter()
        .map(|stock| stock.good.as_str())
        .collect();
    sqlx::query(
        "DELETE FROM stocks
         WHERE NOT EXISTS (
            SELECT 1 FROM UNNEST($1::int[], $2::text[]) AS t(room_id, good)
            WHERE stocks.room_id = t.room_id AND stocks.good = t.good
         )",
    )
    .bind(&stock_rooms)
    .bind(&stock_goods)
    .execute(&mut **tx)
    .await?;

    let crop_rooms: Vec<i32> = stored.crops.iter().map(|crop| crop.room_id).collect();
    sqlx::query("DELETE FROM crops WHERE NOT (room_id = ANY($1::int[]))")
        .bind(&crop_rooms)
        .execute(&mut **tx)
        .await?;

    let crew_ids: Vec<i32> = stored.crew.iter().map(|member| member.id).collect();
    sqlx::query("DELETE FROM crew WHERE NOT (id = ANY($1::int[]))")
        .bind(&crew_ids)
        .execute(&mut **tx)
        .await?;

    let door_ids: Vec<i32> = stored.doors.iter().map(|door| door.id).collect();
    sqlx::query("DELETE FROM doors WHERE NOT (id = ANY($1::int[]))")
        .bind(&door_ids)
        .execute(&mut **tx)
        .await?;

    let station_ids: Vec<i32> = stored.stations.iter().map(|station| station.id).collect();
    sqlx::query("DELETE FROM stations WHERE NOT (id = ANY($1::int[]))")
        .bind(&station_ids)
        .execute(&mut **tx)
        .await?;

    let room_ids: Vec<i32> = stored.rooms.iter().map(|room| room.id).collect();
    sqlx::query("DELETE FROM rooms WHERE NOT (id = ANY($1::int[]))")
        .bind(&room_ids)
        .execute(&mut **tx)
        .await?;

    let deck_indexes: Vec<i16> = stored.decks.iter().map(|deck| deck.index).collect();
    sqlx::query("DELETE FROM decks WHERE NOT (index = ANY($1::smallint[]))")
        .bind(&deck_indexes)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn upsert_decks(tx: &mut Transaction<'_, Postgres>, decks: &[DeckRow]) -> anyhow::Result<()> {
    if decks.is_empty() {
        return Ok(());
    }
    let indexes: Vec<i16> = decks.iter().map(|deck| deck.index).collect();
    let names: Vec<&str> = decks.iter().map(|deck| deck.name.as_str()).collect();
    sqlx::query(
        "INSERT INTO decks (index, name)
         SELECT * FROM UNNEST($1::smallint[], $2::text[])
         ON CONFLICT (index) DO UPDATE SET name = EXCLUDED.name
         WHERE decks.name IS DISTINCT FROM EXCLUDED.name",
    )
    .bind(&indexes)
    .bind(&names)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn upsert_rooms(tx: &mut Transaction<'_, Postgres>, rooms: &[RoomRow]) -> anyhow::Result<()> {
    if rooms.is_empty() {
        return Ok(());
    }
    let ids: Vec<i32> = rooms.iter().map(|room| room.id).collect();
    let decks: Vec<i16> = rooms.iter().map(|room| room.deck).collect();
    let kinds: Vec<&str> = rooms.iter().map(|room| room.kind.as_str()).collect();
    let names: Vec<&str> = rooms.iter().map(|room| room.name.as_str()).collect();
    let polygons: Vec<&str> = rooms.iter().map(|room| room.polygon.as_str()).collect();
    sqlx::query(
        "INSERT INTO rooms (id, deck, kind, name, polygon)
         SELECT id, deck, kind, name, polygon::jsonb
         FROM UNNEST($1::int[], $2::smallint[], $3::text[], $4::text[], $5::text[])
            AS t(id, deck, kind, name, polygon)
         ON CONFLICT (id) DO UPDATE SET
            deck = EXCLUDED.deck,
            kind = EXCLUDED.kind,
            name = EXCLUDED.name,
            polygon = EXCLUDED.polygon
         WHERE (rooms.deck, rooms.kind, rooms.name, rooms.polygon)
           IS DISTINCT FROM (EXCLUDED.deck, EXCLUDED.kind, EXCLUDED.name, EXCLUDED.polygon)",
    )
    .bind(&ids)
    .bind(&decks)
    .bind(&kinds)
    .bind(&names)
    .bind(&polygons)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn upsert_doors(tx: &mut Transaction<'_, Postgres>, doors: &[DoorRow]) -> anyhow::Result<()> {
    if doors.is_empty() {
        return Ok(());
    }
    let ids: Vec<i32> = doors.iter().map(|door| door.id).collect();
    let from_rooms: Vec<i32> = doors.iter().map(|door| door.from_room).collect();
    let to_rooms: Vec<i32> = doors.iter().map(|door| door.to_room).collect();
    let classes: Vec<&str> = doors.iter().map(|door| door.class.as_str()).collect();
    sqlx::query(
        "INSERT INTO doors (id, from_room, to_room, class)
         SELECT * FROM UNNEST($1::int[], $2::int[], $3::int[], $4::text[])
         ON CONFLICT (id) DO UPDATE SET
            from_room = EXCLUDED.from_room,
            to_room = EXCLUDED.to_room,
            class = EXCLUDED.class
         WHERE (doors.from_room, doors.to_room, doors.class)
           IS DISTINCT FROM (EXCLUDED.from_room, EXCLUDED.to_room, EXCLUDED.class)",
    )
    .bind(&ids)
    .bind(&from_rooms)
    .bind(&to_rooms)
    .bind(&classes)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn upsert_stations(
    tx: &mut Transaction<'_, Postgres>,
    stations: &[StationRow],
) -> anyhow::Result<()> {
    if stations.is_empty() {
        return Ok(());
    }
    let ids: Vec<i32> = stations.iter().map(|station| station.id).collect();
    let room_ids: Vec<i32> = stations.iter().map(|station| station.room_id).collect();
    let recipes: Vec<Option<&str>> = stations
        .iter()
        .map(|station| station.recipe.as_deref())
        .collect();
    sqlx::query(
        "INSERT INTO stations (id, room_id, recipe)
         SELECT * FROM UNNEST($1::int[], $2::int[], $3::text[])
         ON CONFLICT (id) DO UPDATE SET
            room_id = EXCLUDED.room_id,
            recipe = EXCLUDED.recipe
         WHERE (stations.room_id, stations.recipe)
           IS DISTINCT FROM (EXCLUDED.room_id, EXCLUDED.recipe)",
    )
    .bind(&ids)
    .bind(&room_ids)
    .bind(&recipes)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn upsert_crew(tx: &mut Transaction<'_, Postgres>, crew: &[CrewRow]) -> anyhow::Result<()> {
    if crew.is_empty() {
        return Ok(());
    }
    let ids: Vec<i32> = crew.iter().map(|member| member.id).collect();
    let names: Vec<&str> = crew.iter().map(|member| member.name.as_str()).collect();
    let departments: Vec<&str> = crew
        .iter()
        .map(|member| member.department.as_str())
        .collect();
    let skills: Vec<&str> = crew.iter().map(|member| member.skill.as_str()).collect();
    let room_ids: Vec<i32> = crew.iter().map(|member| member.room_id).collect();
    let xs: Vec<f64> = crew.iter().map(|member| member.x).collect();
    let ys: Vec<f64> = crew.iter().map(|member| member.y).collect();
    let decks: Vec<i16> = crew.iter().map(|member| member.deck).collect();
    let hungers: Vec<f64> = crew.iter().map(|member| member.hunger).collect();
    let thirsts: Vec<f64> = crew.iter().map(|member| member.thirst).collect();
    let fatigues: Vec<f64> = crew.iter().map(|member| member.fatigue).collect();
    let healths: Vec<f64> = crew.iter().map(|member| member.health).collect();
    let activities: Vec<&str> = crew.iter().map(|member| member.activity.as_str()).collect();
    let berth_ids: Vec<i32> = crew.iter().map(|member| member.berth_id).collect();
    let station_ids: Vec<Option<i32>> = crew.iter().map(|member| member.station_id).collect();
    let watch_offsets: Vec<i32> = crew.iter().map(|member| member.watch_offset_min).collect();
    let companionships: Vec<f64> = crew.iter().map(|member| member.companionship).collect();
    sqlx::query(
        "INSERT INTO crew (
            id, name, department, skill, room_id, x, y, deck, hunger, thirst, fatigue, health,
            activity, berth_id, station_id, watch_offset_min, companionship
         )
         SELECT * FROM UNNEST(
            $1::int[], $2::text[], $3::text[], $4::text[], $5::int[], $6::float8[], $7::float8[],
            $8::smallint[], $9::float8[], $10::float8[], $11::float8[], $12::float8[], $13::text[],
            $14::int[], $15::int[], $16::int[], $17::float8[]
         )
         ON CONFLICT (id) DO UPDATE SET
            name = EXCLUDED.name,
            department = EXCLUDED.department,
            skill = EXCLUDED.skill,
            room_id = EXCLUDED.room_id,
            x = EXCLUDED.x,
            y = EXCLUDED.y,
            deck = EXCLUDED.deck,
            hunger = EXCLUDED.hunger,
            thirst = EXCLUDED.thirst,
            fatigue = EXCLUDED.fatigue,
            health = EXCLUDED.health,
            activity = EXCLUDED.activity,
            berth_id = EXCLUDED.berth_id,
            station_id = EXCLUDED.station_id,
            watch_offset_min = EXCLUDED.watch_offset_min,
            companionship = EXCLUDED.companionship
         WHERE (crew.name, crew.department, crew.skill, crew.room_id, crew.x, crew.y, crew.deck,
                crew.hunger, crew.thirst, crew.fatigue, crew.health, crew.activity, crew.berth_id,
                crew.station_id, crew.watch_offset_min, crew.companionship)
           IS DISTINCT FROM (EXCLUDED.name, EXCLUDED.department, EXCLUDED.skill, EXCLUDED.room_id,
                EXCLUDED.x, EXCLUDED.y, EXCLUDED.deck, EXCLUDED.hunger, EXCLUDED.thirst,
                EXCLUDED.fatigue, EXCLUDED.health, EXCLUDED.activity, EXCLUDED.berth_id,
                EXCLUDED.station_id, EXCLUDED.watch_offset_min, EXCLUDED.companionship)",
    )
    .bind(&ids)
    .bind(&names)
    .bind(&departments)
    .bind(&skills)
    .bind(&room_ids)
    .bind(&xs)
    .bind(&ys)
    .bind(&decks)
    .bind(&hungers)
    .bind(&thirsts)
    .bind(&fatigues)
    .bind(&healths)
    .bind(&activities)
    .bind(&berth_ids)
    .bind(&station_ids)
    .bind(&watch_offsets)
    .bind(&companionships)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn upsert_stocks(
    tx: &mut Transaction<'_, Postgres>,
    stocks: &[StockRow],
) -> anyhow::Result<()> {
    if stocks.is_empty() {
        return Ok(());
    }
    let room_ids: Vec<i32> = stocks.iter().map(|stock| stock.room_id).collect();
    let goods: Vec<&str> = stocks.iter().map(|stock| stock.good.as_str()).collect();
    let qtys: Vec<f64> = stocks.iter().map(|stock| stock.qty).collect();
    sqlx::query(
        "INSERT INTO stocks (room_id, good, qty)
         SELECT * FROM UNNEST($1::int[], $2::text[], $3::float8[])
         ON CONFLICT (room_id, good) DO UPDATE SET qty = EXCLUDED.qty
         WHERE stocks.qty IS DISTINCT FROM EXCLUDED.qty",
    )
    .bind(&room_ids)
    .bind(&goods)
    .bind(&qtys)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn upsert_jobs(tx: &mut Transaction<'_, Postgres>, jobs: &[JobRow]) -> anyhow::Result<()> {
    if jobs.is_empty() {
        return Ok(());
    }
    let ids: Vec<i32> = jobs.iter().map(|job| job.id).collect();
    let station_ids: Vec<i32> = jobs.iter().map(|job| job.station_id).collect();
    let recipes: Vec<&str> = jobs.iter().map(|job| job.recipe.as_str()).collect();
    let elapsed: Vec<f64> = jobs.iter().map(|job| job.elapsed_seconds).collect();
    sqlx::query(
        "INSERT INTO jobs (id, station_id, recipe, elapsed_seconds)
         SELECT * FROM UNNEST($1::int[], $2::int[], $3::text[], $4::float8[])
         ON CONFLICT (id) DO UPDATE SET
            station_id = EXCLUDED.station_id,
            recipe = EXCLUDED.recipe,
            elapsed_seconds = EXCLUDED.elapsed_seconds
         WHERE (jobs.station_id, jobs.recipe, jobs.elapsed_seconds)
           IS DISTINCT FROM (EXCLUDED.station_id, EXCLUDED.recipe, EXCLUDED.elapsed_seconds)",
    )
    .bind(&ids)
    .bind(&station_ids)
    .bind(&recipes)
    .bind(&elapsed)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn upsert_crops(tx: &mut Transaction<'_, Postgres>, crops: &[CropRow]) -> anyhow::Result<()> {
    if crops.is_empty() {
        return Ok(());
    }
    let room_ids: Vec<i32> = crops.iter().map(|crop| crop.room_id).collect();
    let progress: Vec<f64> = crops.iter().map(|crop| crop.progress_days).collect();
    let areas: Vec<f64> = crops.iter().map(|crop| crop.area_m2).collect();
    sqlx::query(
        "INSERT INTO crops (room_id, progress_days, area_m2)
         SELECT * FROM UNNEST($1::int[], $2::float8[], $3::float8[])
         ON CONFLICT (room_id) DO UPDATE SET
            progress_days = EXCLUDED.progress_days,
            area_m2 = EXCLUDED.area_m2
         WHERE (crops.progress_days, crops.area_m2)
           IS DISTINCT FROM (EXCLUDED.progress_days, EXCLUDED.area_m2)",
    )
    .bind(&room_ids)
    .bind(&progress)
    .bind(&areas)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

struct StoredWorld {
    meta: MetaRow,
    decks: Vec<DeckRow>,
    rooms: Vec<RoomRow>,
    doors: Vec<DoorRow>,
    stations: Vec<StationRow>,
    crew: Vec<CrewRow>,
    stocks: Vec<StockRow>,
    jobs: Vec<JobRow>,
    crops: Vec<CropRow>,
}

#[derive(sqlx::FromRow)]
struct MetaRow {
    seed: i64,
    last_tick_unix: i64,
    solar_kw: f64,
    next_job_id: i32,
    power_json: String,
    support_json: String,
    economy_json: String,
    island_json: String,
}

#[derive(sqlx::FromRow)]
struct DeckRow {
    index: i16,
    name: String,
}

#[derive(sqlx::FromRow)]
struct RoomRow {
    id: i32,
    deck: i16,
    kind: String,
    name: String,
    polygon: String,
}

#[derive(sqlx::FromRow)]
struct DoorRow {
    id: i32,
    from_room: i32,
    to_room: i32,
    class: String,
}

fn door_class_label(class: DoorClass) -> &'static str {
    match class {
        DoorClass::B => "B",
        DoorClass::A60 => "A-60",
    }
}

fn door_class_from_label(label: &str) -> DoorClass {
    match label {
        "A-60" => DoorClass::A60,
        _ => DoorClass::B,
    }
}

#[derive(sqlx::FromRow)]
struct StationRow {
    id: i32,
    room_id: i32,
    recipe: Option<String>,
}

#[derive(sqlx::FromRow)]
struct CrewRow {
    id: i32,
    name: String,
    department: String,
    skill: String,
    room_id: i32,
    x: f64,
    y: f64,
    deck: i16,
    hunger: f64,
    thirst: f64,
    fatigue: f64,
    health: f64,
    activity: String,
    berth_id: i32,
    station_id: Option<i32>,
    watch_offset_min: i32,
    companionship: f64,
}

#[derive(sqlx::FromRow)]
struct StockRow {
    room_id: i32,
    good: String,
    qty: f64,
}

#[derive(sqlx::FromRow)]
struct JobRow {
    id: i32,
    station_id: i32,
    recipe: String,
    elapsed_seconds: f64,
}

#[derive(sqlx::FromRow)]
struct CropRow {
    room_id: i32,
    progress_days: f64,
    area_m2: f64,
}

fn encode_world(world: &World) -> StoredWorld {
    StoredWorld {
        meta: MetaRow {
            seed: i64::try_from(world.seed).unwrap_or(i64::MAX),
            last_tick_unix: world.last_tick_unix,
            solar_kw: world.solar_kw,
            next_job_id: i32::try_from(world.next_job_id).unwrap_or(i32::MAX),
            power_json: serde_json::to_string(&world.power).expect("power report"),
            support_json: serde_json::to_string(&world.support).expect("support plant"),
            economy_json: serde_json::to_string(&world.economy).expect("hotel economy"),
            island_json: serde_json::to_string(&world.island).expect("island"),
        },
        decks: world
            .decks
            .iter()
            .map(|deck| DeckRow {
                index: i16::from(deck.index),
                name: deck.name.clone(),
            })
            .collect(),
        rooms: world
            .rooms
            .iter()
            .map(|room| RoomRow {
                id: room.id as i32,
                deck: i16::from(room.deck),
                kind: enum_str(&room.kind),
                name: room.name.clone(),
                polygon: serde_json::to_string(&room.polygon).expect("polygon"),
            })
            .collect(),
        doors: world
            .doors
            .iter()
            .map(|door| DoorRow {
                id: door.id as i32,
                from_room: door.from_room as i32,
                to_room: door.to_room as i32,
                class: door_class_label(door.class).to_string(),
            })
            .collect(),
        stations: world
            .stations
            .iter()
            .map(|station| StationRow {
                id: station.id as i32,
                room_id: station.room_id as i32,
                recipe: station.recipe.map(|recipe| enum_str(&recipe)),
            })
            .collect(),
        crew: world
            .crew
            .iter()
            .map(|crew| CrewRow {
                id: crew.id as i32,
                name: crew.name.clone(),
                department: enum_str(&crew.department),
                skill: enum_str(&crew.skill),
                room_id: crew.room_id as i32,
                x: f64::from(crew.x),
                y: f64::from(crew.y),
                deck: i16::from(crew.deck),
                hunger: crew.hunger,
                thirst: crew.thirst,
                fatigue: crew.fatigue,
                health: crew.health,
                activity: enum_str(&crew.activity),
                berth_id: crew.berth_id as i32,
                station_id: crew.station_id.map(|id| id as i32),
                watch_offset_min: crew.watch_offset_min as i32,
                companionship: crew.companionship,
            })
            .collect(),
        stocks: world
            .stocks
            .iter()
            .map(|stock| StockRow {
                room_id: stock.room_id as i32,
                good: enum_str(&stock.good),
                qty: stock.qty,
            })
            .collect(),
        jobs: world
            .jobs
            .iter()
            .map(|job| JobRow {
                id: job.id as i32,
                station_id: job.station_id as i32,
                recipe: enum_str(&job.recipe),
                elapsed_seconds: job.elapsed_seconds,
            })
            .collect(),
        crops: world
            .crops
            .iter()
            .map(|crop| CropRow {
                room_id: crop.room_id as i32,
                progress_days: crop.progress_days,
                area_m2: crop.area_m2,
            })
            .collect(),
    }
}

fn decode_world(stored: StoredWorld) -> anyhow::Result<World> {
    let power: PowerReport = serde_json::from_str(&stored.meta.power_json)?;
    let support: SupportPlant =
        if stored.meta.support_json.trim().is_empty() || stored.meta.support_json.trim() == "{}" {
            SupportPlant::default()
        } else {
            serde_json::from_str(&stored.meta.support_json)?
        };
    let economy: HotelEconomy =
        if stored.meta.economy_json.trim().is_empty() || stored.meta.economy_json.trim() == "{}" {
            HotelEconomy::default()
        } else {
            serde_json::from_str(&stored.meta.economy_json)?
        };
    let island: Island =
        if stored.meta.island_json.trim().is_empty() || stored.meta.island_json.trim() == "{}" {
            Island::default()
        } else {
            serde_json::from_str(&stored.meta.island_json)?
        };
    let mut world = World {
        seed: u64::try_from(stored.meta.seed).unwrap_or(0),
        last_tick_unix: stored.meta.last_tick_unix,
        solar_kw: stored.meta.solar_kw,
        next_job_id: u32::try_from(stored.meta.next_job_id).unwrap_or(0),
        power,
        support,
        economy,
        island,
        decks: stored
            .decks
            .into_iter()
            .map(|deck| Deck {
                index: deck.index as u8,
                name: deck.name,
            })
            .collect(),
        rooms: stored
            .rooms
            .into_iter()
            .map(|room| {
                Ok(Room {
                    id: room.id as u32,
                    deck: room.deck as u8,
                    kind: enum_from(&room.kind)?,
                    name: room.name,
                    polygon: serde_json::from_str(&room.polygon)?,
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?,
        doors: stored
            .doors
            .into_iter()
            .map(|door| Door {
                id: door.id as u32,
                from_room: door.from_room as u32,
                to_room: door.to_room as u32,
                class: door_class_from_label(&door.class),
            })
            .collect(),
        stations: stored
            .stations
            .into_iter()
            .map(|station| {
                Ok(Station {
                    id: station.id as u32,
                    room_id: station.room_id as u32,
                    recipe: station
                        .recipe
                        .as_deref()
                        .map(enum_from::<RecipeId>)
                        .transpose()?,
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?,
        crew: stored
            .crew
            .into_iter()
            .map(|crew| {
                Ok(CrewMember {
                    id: crew.id as u32,
                    name: crew.name,
                    department: enum_from::<Department>(&crew.department)?,
                    skill: enum_from::<Skill>(&crew.skill)?,
                    room_id: crew.room_id as u32,
                    x: crew.x as f32,
                    y: crew.y as f32,
                    deck: crew.deck as u8,
                    hunger: crew.hunger,
                    thirst: crew.thirst,
                    fatigue: crew.fatigue,
                    health: crew.health,
                    activity: enum_from::<Activity>(&crew.activity)?,
                    berth_id: crew.berth_id as u32,
                    station_id: crew.station_id.map(|id| id as u32),
                    watch_offset_min: crew.watch_offset_min as u32,
                    companionship: crew.companionship,
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?,
        stocks: stored
            .stocks
            .into_iter()
            .map(|stock| {
                Ok(Stock {
                    room_id: stock.room_id as u32,
                    good: enum_from::<Good>(&stock.good)?,
                    qty: stock.qty,
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?,
        jobs: stored
            .jobs
            .into_iter()
            .map(|job| {
                Ok(Job {
                    id: job.id as u32,
                    station_id: job.station_id as u32,
                    recipe: enum_from::<RecipeId>(&job.recipe)?,
                    elapsed_seconds: job.elapsed_seconds,
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?,
        crops: stored
            .crops
            .into_iter()
            .map(|crop| Crop {
                room_id: crop.room_id as u32,
                progress_days: crop.progress_days,
                area_m2: crop.area_m2,
            })
            .collect(),
    };
    world.hydrate_support();
    world.hydrate_economy();
    world.hydrate_island();
    Ok(world)
}

fn enum_str<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value).expect("enum") {
        Value::String(text) => text,
        other => other.to_string(),
    }
}

fn enum_from<T: DeserializeOwned>(text: &str) -> anyhow::Result<T> {
    serde_json::from_value(Value::String(text.to_string())).context("parse enum")
}

/// Open a saved world or seed one, then apply elapsed real time.
pub async fn bootstrap_world(pool: &PgPool) -> anyhow::Result<World> {
    migrate(pool).await?;
    let now = chrono::Utc::now().timestamp();
    let mut world = if let Some(world) = load_world(pool).await? {
        if saved_layout_matches(&world) && world.crew.len() == sim::POPULATION {
            world
        } else {
            tracing::warn!(
                "Saved rooms do not match the Icon deck plan; generating a new ship from the stored seed"
            );
            let tick = world.last_tick_unix;
            let aligned = tick - tick.rem_euclid(60);
            World::generate(world.seed, aligned).map_err(|error| anyhow::anyhow!(error))?
        }
    } else {
        let aligned = now - now.rem_euclid(60);
        World::generate(WORLD_SEED, aligned).map_err(|error| anyhow::anyhow!(error))?
    };
    let from = world.last_tick_unix;
    world.catch_up_to(now);
    if world.last_tick_unix != from {
        tracing::info!(
            "Caught the ship up from unix {from} to {}",
            world.last_tick_unix
        );
    }
    save_world(pool, &world).await?;
    crate::midgard::ensure_seeded(pool, &world).await?;
    crate::midgard::sync_world(pool, &world).await?;
    match crate::midgard::post_process_flows(pool, &world).await {
        Ok(true) => {
            world.clear_posted_lng_burn();
            save_world(pool, &world).await?;
        }
        Ok(false) => {}
        Err(error) => tracing::warn!("Midgard process posting skipped: {error}"),
    }
    Ok(world)
}

/// Stable seed for the first persistent world. Layout does not roll this.
pub const WORLD_SEED: u64 = 0x7469_6D65_6865_6C6D;

/// The saved ship is the one this build generates. A renamed deck or a missing
/// Icon neighborhood means the stored rectangles are from an older plan.
fn saved_layout_matches(world: &World) -> bool {
    world.decks.len() == sim::DECK_COUNT
        && world
            .decks
            .iter()
            .zip(sim::DECK_NAMES)
            .all(|(deck, name)| deck.name == name)
        && world
            .rooms
            .iter()
            .any(|room| room.deck == 8 && room.name == "Central Park")
        && world
            .rooms
            .iter()
            .any(|room| room.deck == 0 && room.name == "Gas generator hall")
        && world
            .rooms
            .iter()
            .any(|room| room.deck == 1 && room.name == "Wastewater and incinerator")
        && world
            .rooms
            .iter()
            .any(|room| room.deck == 4 && room.name == "Casino Royale")
        && world
            .rooms
            .iter()
            .any(|room| room.deck == 3 && room.name == "Emergency Centre")
        && world.rooms.iter().any(|room| {
            room.deck == 4
                && room.name == "Corridor"
                && room
                    .polygon
                    .iter()
                    .any(|point| (point[0] - 148.0).abs() < 0.2 && (point[1] - 26.0).abs() < 0.2)
        })
        && world.rooms.iter().any(|room| {
            room.deck == 9
                && room.kind == sim::RoomKind::Head
                && room
                    .polygon
                    .iter()
                    .any(|point| (point[0] - 48.0).abs() < 0.2)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim::MemoryStore;

    fn hex_encode(bytes: &[u8]) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
        out
    }

    #[test]
    fn a_saved_world_must_match_the_icon_deck_plan() {
        let world = World::generate(1, 0).expect("world");
        assert!(saved_layout_matches(&world));
        let mut stale = world;
        stale.decks[8].name = "Carpentry Deck".to_string();
        assert!(!saved_layout_matches(&stale));
    }

    #[test]
    fn embedded_migration_checksum_matches_the_sql_file() {
        let migrator = sqlx::migrate!("./migrations");
        let migration = migrator
            .migrations
            .iter()
            .find(|migration| migration.version == 1)
            .expect("version 1");
        assert_eq!(migration.description.as_ref(), "sim world");
        assert_eq!(
            hex_encode(migration.checksum.as_ref()),
            "aef2ddacb6e8bc1dd89506a3a910cdfe592b652f4a202ebc83ad40a85a33fb805da412a61799e6bc4842b74d1115ea54"
        );
        let companionship = migrator
            .migrations
            .iter()
            .find(|migration| migration.version == 2)
            .expect("version 2");
        assert_eq!(companionship.description.as_ref(), "companionship");
        assert_eq!(
            hex_encode(companionship.checksum.as_ref()),
            "4985ae9c4847fe7d1361e1dce7efbe680038ab7d7250d2dfc488d90b5ecbb154ca2ea4eb69edfe5d2a386d5c523a2e46"
        );
    }

    #[test]
    fn migration_history_classifies_recorded_rows() {
        let checksum = b"abc";
        let expected = [(1_i64, checksum.as_slice())];
        let applied = [MigrationRow {
            version: 1,
            checksum: checksum.to_vec(),
            success: true,
        }];
        assert_eq!(
            classify_migration_history(None, &expected),
            MigrationHistory::Missing
        );
        assert_eq!(
            classify_migration_history(Some(&[]), &expected),
            MigrationHistory::Pending
        );
        assert_eq!(
            classify_migration_history(Some(&applied), &expected),
            MigrationHistory::Current
        );
        assert_eq!(
            classify_migration_history(
                Some(&[MigrationRow {
                    version: 1,
                    checksum: b"nope".to_vec(),
                    success: true,
                }]),
                &expected
            ),
            MigrationHistory::Diverged(
                "migration 1 checksum does not match this server".to_string()
            )
        );
        assert_eq!(
            classify_migration_history(
                Some(&[MigrationRow {
                    version: 1,
                    checksum: checksum.to_vec(),
                    success: false,
                }]),
                &expected
            ),
            MigrationHistory::Diverged("migration 1 is recorded as failed".to_string())
        );
        assert_eq!(
            classify_migration_history(
                Some(&[MigrationRow {
                    version: 9,
                    checksum: checksum.to_vec(),
                    success: true,
                }]),
                &expected
            ),
            MigrationHistory::Diverged(
                "migration 9 is recorded but is not in this server".to_string()
            )
        );
    }

    #[test]
    fn encoded_rows_round_trip_and_memory_store() {
        let mut world = World::generate(WORLD_SEED, 1_700_000_000).expect("world");
        world.step();
        let loaded = decode_world(encode_world(&world)).expect("decode");
        assert_eq!(loaded, world);

        let mut memory = MemoryStore::default();
        memory.save(&loaded);
        assert_eq!(memory.load().as_ref(), Some(&loaded));
    }

    static DB_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    #[tokio::test]
    async fn batched_save_round_trips_a_generated_world() {
        dotenv::dotenv().ok();
        let Ok(database_url) = std::env::var("DATABASE_URL") else {
            return;
        };
        let _guard = DB_TEST_LOCK.lock().await;
        let pool = create_pool(&database_url).await.expect("pool");
        migrate(&pool).await.expect("migrate");
        let mut world = World::generate(WORLD_SEED, 1_700_000_000).expect("world");
        world.step();
        let started = Instant::now();
        save_world(&pool, &world).await.expect("save");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "save_world took {:?}",
            started.elapsed()
        );
        let mut loaded = load_world(&pool).await.expect("load").expect("saved world");
        loaded.stocks.sort_by(|left, right| {
            left.room_id
                .cmp(&right.room_id)
                .then(enum_str(&left.good).cmp(&enum_str(&right.good)))
        });
        world.stocks.sort_by(|left, right| {
            left.room_id
                .cmp(&right.room_id)
                .then(enum_str(&left.good).cmp(&enum_str(&right.good)))
        });
        assert_eq!(loaded, world);
    }

    async fn layout_ctids(pool: &PgPool) -> (String, String, String, String) {
        let deck = sqlx::query_scalar("SELECT ctid::text FROM decks WHERE index = 0")
            .fetch_one(pool)
            .await
            .expect("deck ctid");
        let room = sqlx::query_scalar("SELECT ctid::text FROM rooms WHERE id = 1")
            .fetch_one(pool)
            .await
            .expect("room ctid");
        let door = sqlx::query_scalar("SELECT ctid::text FROM doors WHERE id = 1")
            .fetch_one(pool)
            .await
            .expect("door ctid");
        let station = sqlx::query_scalar("SELECT ctid::text FROM stations WHERE id = 1")
            .fetch_one(pool)
            .await
            .expect("station ctid");
        (deck, room, door, station)
    }

    fn sort_stocks(world: &mut World) {
        world.stocks.sort_by(|left, right| {
            left.room_id
                .cmp(&right.room_id)
                .then(enum_str(&left.good).cmp(&enum_str(&right.good)))
        });
    }

    #[tokio::test]
    async fn save_leaves_unchanged_layout_rows_in_place() {
        dotenv::dotenv().ok();
        let Ok(database_url) = std::env::var("DATABASE_URL") else {
            return;
        };
        let _guard = DB_TEST_LOCK.lock().await;
        let pool = create_pool(&database_url).await.expect("pool");
        migrate(&pool).await.expect("migrate");
        let mut world = World::generate(WORLD_SEED, 1_700_000_000).expect("world");
        world.step();
        save_world(&pool, &world).await.expect("save");
        let before = layout_ctids(&pool).await;

        save_world(&pool, &world).await.expect("second save");
        assert_eq!(layout_ctids(&pool).await, before);

        world.step();
        save_world(&pool, &world).await.expect("save after step");
        assert_eq!(layout_ctids(&pool).await, before);

        let mut loaded = load_world(&pool).await.expect("load").expect("saved world");
        sort_stocks(&mut loaded);
        sort_stocks(&mut world);
        assert_eq!(loaded, world);
    }

    #[tokio::test]
    async fn save_deletes_rows_that_left_the_world() {
        dotenv::dotenv().ok();
        let Ok(database_url) = std::env::var("DATABASE_URL") else {
            return;
        };
        let _guard = DB_TEST_LOCK.lock().await;
        let pool = create_pool(&database_url).await.expect("pool");
        migrate(&pool).await.expect("migrate");
        let mut world = World::generate(WORLD_SEED, 1_700_000_000).expect("world");
        world.step();
        save_world(&pool, &world).await.expect("save");

        let removed = world.stocks.pop().expect("stock");
        save_world(&pool, &world).await.expect("save without stock");
        let remaining: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM stocks WHERE room_id = $1 AND good = $2")
                .bind(removed.room_id as i32)
                .bind(enum_str(&removed.good))
                .fetch_one(&pool)
                .await
                .expect("stock count");
        assert_eq!(remaining, 0);

        let mut loaded = load_world(&pool).await.expect("load").expect("saved world");
        sort_stocks(&mut loaded);
        sort_stocks(&mut world);
        assert_eq!(loaded, world);
    }
}
