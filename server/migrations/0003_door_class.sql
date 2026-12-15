-- Door rating. Existing rows stay class B, which is how a save from before A-60 loads.

ALTER TABLE doors ADD COLUMN IF NOT EXISTS class TEXT NOT NULL DEFAULT 'B';
