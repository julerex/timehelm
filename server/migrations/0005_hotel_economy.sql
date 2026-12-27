-- Hotel cash, payroll day, and weekly tender week. Saves from before this
-- column load as an empty object and the server seeds the opening account.

ALTER TABLE world_meta ADD COLUMN IF NOT EXISTS economy_json TEXT NOT NULL DEFAULT '{}';
