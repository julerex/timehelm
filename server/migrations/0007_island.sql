-- Island stores, warehouses, and placement. Saves from before this column
-- load as an empty object and the server seeds the 10 km supply island.

ALTER TABLE world_meta ADD COLUMN IF NOT EXISTS island_json TEXT NOT NULL DEFAULT '{}';
