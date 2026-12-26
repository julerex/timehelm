-- Hotel support plant. Saves from before this column load as an empty object
-- and the server rebuilds the engines from the machinery rooms.

ALTER TABLE world_meta ADD COLUMN IF NOT EXISTS support_json TEXT NOT NULL DEFAULT '{}';
