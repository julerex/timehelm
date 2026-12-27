-- Midgard: mutual-credit books for the ship economy.
-- Unit of account is the megajoule. 1 MJ = 4 US cents.
-- public.crew / rooms / stocks are rewritten every minute, so midgard stores
-- crew_id, room_id, and station_id as plain integers with no foreign keys there.

CREATE SCHEMA IF NOT EXISTS midgard;

CREATE TABLE midgard.books (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    unit TEXT NOT NULL DEFAULT 'MJ' CHECK (unit = 'MJ'),
    usd_cents_per_mj NUMERIC(12, 6) NOT NULL DEFAULT 4 CHECK (usd_cents_per_mj = 4),
    kwh_to_mj NUMERIC(12, 6) NOT NULL DEFAULT 3.6 CHECK (kwh_to_mj = 3.6),
    opened_at_unix BIGINT,
    last_posted_unix BIGINT,
    notes TEXT NOT NULL DEFAULT 'Closed-loop mutual credit. MJ cannot be bought or redeemed for dollars inside the ship.',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

INSERT INTO midgard.books (id) VALUES (1);

-- Parties: crew members, departments, and the ship itself.
CREATE TABLE midgard.party (
    id INTEGER GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('crew', 'department', 'ship')),
    crew_id INTEGER,
    department TEXT,
    name TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'suspended', 'closed')),
    opened_at_unix BIGINT,
    CHECK (
        (kind = 'crew' AND crew_id IS NOT NULL AND department IS NOT NULL)
        OR (kind = 'department' AND crew_id IS NULL AND department IS NOT NULL)
        OR (kind = 'ship' AND crew_id IS NULL AND department IS NULL)
    )
);

CREATE UNIQUE INDEX party_one_ship ON midgard.party (kind) WHERE kind = 'ship';
CREATE UNIQUE INDEX party_one_crew ON midgard.party (crew_id) WHERE kind = 'crew';
CREATE UNIQUE INDEX party_one_department ON midgard.party (department) WHERE kind = 'department';

-- Employment, berth, watch, and clinic panel.
CREATE TABLE midgard.relationship (
    id INTEGER GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    from_party_id INTEGER NOT NULL REFERENCES midgard.party(id),
    to_party_id INTEGER NOT NULL REFERENCES midgard.party(id),
    kind TEXT NOT NULL CHECK (kind IN (
        'employed_by',
        'berthed_in',
        'watches_with',
        'clinic_panel',
        'supplies',
        'member_of'
    )),
    room_id INTEGER,
    station_id INTEGER,
    started_at_unix BIGINT,
    ended_at_unix BIGINT,
    detail TEXT,
    CHECK (from_party_id <> to_party_id)
);

CREATE INDEX relationship_from_idx ON midgard.relationship (from_party_id, kind);
CREATE INDEX relationship_to_idx ON midgard.relationship (to_party_id, kind);

-- Chart of accounts. Mutual-credit current accounts are the Sardex-style wallets.
CREATE TABLE midgard.account (
    id INTEGER GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    party_id INTEGER NOT NULL REFERENCES midgard.party(id),
    code TEXT NOT NULL,
    name TEXT NOT NULL,
    class TEXT NOT NULL CHECK (class IN (
        'mutual_credit',
        'asset',
        'liability',
        'equity',
        'revenue',
        'expense'
    )),
    normal_balance TEXT NOT NULL CHECK (normal_balance IN ('debit', 'credit')),
    UNIQUE (party_id, code)
);

CREATE INDEX account_class_idx ON midgard.account (class);

-- Credit line and optional positive-balance cap, both in MJ.
CREATE TABLE midgard.credit_facility (
    account_id INTEGER PRIMARY KEY REFERENCES midgard.account(id),
    credit_limit_mj NUMERIC(20, 6) NOT NULL CHECK (credit_limit_mj >= 0),
    positive_cap_mj NUMERIC(20, 6) CHECK (positive_cap_mj IS NULL OR positive_cap_mj >= 0),
    opened_at_unix BIGINT
);

-- Cached balances. Mutual-credit balances across the ship must sum to zero.
CREATE TABLE midgard.account_balance (
    account_id INTEGER PRIMARY KEY REFERENCES midgard.account(id),
    balance_mj NUMERIC(20, 6) NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE midgard.journal (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    posted_at_unix BIGINT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN (
        'opening',
        'transfer',
        'wage',
        'sale',
        'purchase',
        'inventory',
        'production',
        'harvest',
        'shipment',
        'premium',
        'claim',
        'spoilage',
        'energy',
        'adjustment'
    )),
    memo TEXT NOT NULL,
    source_kind TEXT,
    source_id TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX journal_posted_idx ON midgard.journal (posted_at_unix, kind);

CREATE TABLE midgard.journal_line (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    journal_id BIGINT NOT NULL REFERENCES midgard.journal(id),
    account_id INTEGER NOT NULL REFERENCES midgard.account(id),
    debit_mj NUMERIC(20, 6) NOT NULL DEFAULT 0 CHECK (debit_mj >= 0),
    credit_mj NUMERIC(20, 6) NOT NULL DEFAULT 0 CHECK (credit_mj >= 0),
    qty DOUBLE PRECISION,
    good TEXT,
    room_id INTEGER,
    memo TEXT,
    CHECK (
        (debit_mj > 0 AND credit_mj = 0)
        OR (credit_mj > 0 AND debit_mj = 0)
    )
);

CREATE INDEX journal_line_journal_idx ON midgard.journal_line (journal_id);
CREATE INDEX journal_line_account_idx ON midgard.journal_line (account_id);

-- Catalog prices in MJ per stock unit.
CREATE TABLE midgard.price (
    good TEXT PRIMARY KEY,
    mj_per_unit NUMERIC(20, 6) NOT NULL CHECK (mj_per_unit >= 0),
    unit TEXT NOT NULL,
    basis TEXT NOT NULL
);

INSERT INTO midgard.price (good, mj_per_unit, unit, basis) VALUES
    ('flour_kg', 15.0, 'kg', 'cereal metabolizable energy'),
    ('water_l', 0.0126, 'L', 'desalination at 3.5 kWh per m3 fresh water'),
    ('salt_kg', 0.5, 'kg', 'process energy allowance'),
    ('yeast_kg', 15.0, 'kg', 'food-process energy allowance'),
    ('bread_kg', 11.0, 'kg', 'baked cereal metabolizable energy'),
    ('vegetables_kg', 1.5, 'kg', 'fresh produce metabolizable energy'),
    ('fish_kg', 5.5, 'kg', 'fish metabolizable energy'),
    ('meal_kg', 8.0, 'kg', 'cooked meal metabolizable energy'),
    ('fibre_kg', 8.0, 'kg', 'embodied process energy'),
    ('cloth_kg', 20.0, 'kg', 'embodied process energy'),
    ('garment_kg', 25.0, 'kg', 'embodied process energy'),
    ('timber_kg', 18.0, 'kg', 'embodied biomass energy'),
    ('plank_kg', 20.0, 'kg', 'embodied process energy'),
    ('metal_kg', 25.0, 'kg', 'embodied process energy'),
    ('scrap_kg', 8.0, 'kg', 'recoverable embodied energy'),
    ('tool_kg', 40.0, 'kg', 'embodied process energy'),
    ('medical_kg', 80.0, 'kg', 'manufactured supply allowance'),
    ('nutrient_kg', 10.0, 'kg', 'hydroponic input allowance'),
    ('compost_kg', 2.0, 'kg', 'soil amendment allowance'),
    ('lng_kg', 50.0, 'kg', 'lower heating value of LNG'),
    ('wastewater_l', 0.005, 'L', 'treatment energy allowance'),
    ('seawater_l', 0, 'L', 'environmental source'),
    ('brine_l', 0, 'L', 'environmental sink'),
    ('water_vapor_kg', 0, 'kg', 'environmental sink'),
    ('process_loss_kg', 0, 'kg', 'environmental sink');

CREATE TABLE midgard.labor_rate (
    skill TEXT PRIMARY KEY,
    mj_per_hour NUMERIC(20, 6) NOT NULL CHECK (mj_per_hour > 0),
    basis TEXT NOT NULL
);

INSERT INTO midgard.labor_rate (skill, mj_per_hour, basis) VALUES
    ('engineering', 300, 'social wage at 1 MJ = 4 cents, 12 USD per hour'),
    ('cooking', 300, 'social wage at 1 MJ = 4 cents, 12 USD per hour'),
    ('baking', 300, 'social wage at 1 MJ = 4 cents, 12 USD per hour'),
    ('farming', 300, 'social wage at 1 MJ = 4 cents, 12 USD per hour'),
    ('fishing', 300, 'social wage at 1 MJ = 4 cents, 12 USD per hour'),
    ('medicine', 350, 'clinic wage at 1 MJ = 4 cents, 14 USD per hour'),
    ('carpentry', 300, 'social wage at 1 MJ = 4 cents, 12 USD per hour'),
    ('metalwork', 300, 'social wage at 1 MJ = 4 cents, 12 USD per hour'),
    ('sewing', 300, 'social wage at 1 MJ = 4 cents, 12 USD per hour'),
    ('seamanship', 325, 'bridge wage at 1 MJ = 4 cents, 13 USD per hour'),
    ('general', 275, 'social wage at 1 MJ = 4 cents, 11 USD per hour');

-- Bank: member-to-member mutual credit payments.
CREATE TABLE midgard.transfer (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    journal_id BIGINT NOT NULL UNIQUE REFERENCES midgard.journal(id),
    payer_account_id INTEGER NOT NULL REFERENCES midgard.account(id),
    payee_account_id INTEGER NOT NULL REFERENCES midgard.account(id),
    amount_mj NUMERIC(20, 6) NOT NULL CHECK (amount_mj > 0),
    CHECK (payer_account_id <> payee_account_id)
);

-- Medical insurance.
CREATE TABLE midgard.policy (
    id INTEGER GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    member_party_id INTEGER NOT NULL REFERENCES midgard.party(id),
    insurer_party_id INTEGER NOT NULL REFERENCES midgard.party(id),
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'lapsed', 'closed')),
    premium_mj_per_day NUMERIC(20, 6) NOT NULL CHECK (premium_mj_per_day >= 0),
    deductible_mj NUMERIC(20, 6) NOT NULL DEFAULT 0 CHECK (deductible_mj >= 0),
    opened_at_unix BIGINT,
    UNIQUE (member_party_id, insurer_party_id)
);

CREATE TABLE midgard.coverage (
    id INTEGER GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    policy_id INTEGER NOT NULL REFERENCES midgard.policy(id),
    service TEXT NOT NULL,
    covered_fraction NUMERIC(6, 4) NOT NULL CHECK (covered_fraction >= 0 AND covered_fraction <= 1),
    UNIQUE (policy_id, service)
);

CREATE TABLE midgard.premium (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    policy_id INTEGER NOT NULL REFERENCES midgard.policy(id),
    journal_id BIGINT REFERENCES midgard.journal(id),
    period_start_unix BIGINT NOT NULL,
    period_end_unix BIGINT NOT NULL,
    amount_mj NUMERIC(20, 6) NOT NULL CHECK (amount_mj >= 0),
    status TEXT NOT NULL DEFAULT 'due' CHECK (status IN ('due', 'paid', 'waived'))
);

CREATE TABLE midgard.encounter (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    patient_party_id INTEGER NOT NULL REFERENCES midgard.party(id),
    clinic_party_id INTEGER NOT NULL REFERENCES midgard.party(id),
    medic_party_id INTEGER REFERENCES midgard.party(id),
    room_id INTEGER,
    occurred_at_unix BIGINT NOT NULL,
    medical_kg DOUBLE PRECISION NOT NULL DEFAULT 0,
    health_before DOUBLE PRECISION,
    health_after DOUBLE PRECISION
);

CREATE TABLE midgard.claim (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    policy_id INTEGER NOT NULL REFERENCES midgard.policy(id),
    encounter_id BIGINT REFERENCES midgard.encounter(id),
    journal_id BIGINT REFERENCES midgard.journal(id),
    billed_mj NUMERIC(20, 6) NOT NULL CHECK (billed_mj >= 0),
    paid_mj NUMERIC(20, 6) NOT NULL DEFAULT 0 CHECK (paid_mj >= 0),
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'paid', 'denied'))
);

-- Logistics and warehouse records. room_id matches public.rooms.id.
CREATE TABLE midgard.location (
    room_id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    deck SMALLINT NOT NULL
);

CREATE TABLE midgard.inventory_balance (
    room_id INTEGER NOT NULL REFERENCES midgard.location(room_id),
    good TEXT NOT NULL REFERENCES midgard.price(good),
    qty DOUBLE PRECISION NOT NULL,
    valued_mj NUMERIC(20, 6) NOT NULL,
    updated_at_unix BIGINT NOT NULL,
    PRIMARY KEY (room_id, good)
);

CREATE TABLE midgard.shipment (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    journal_id BIGINT REFERENCES midgard.journal(id),
    from_room_id INTEGER REFERENCES midgard.location(room_id),
    to_room_id INTEGER REFERENCES midgard.location(room_id),
    carrier_party_id INTEGER REFERENCES midgard.party(id),
    departed_at_unix BIGINT,
    arrived_at_unix BIGINT,
    status TEXT NOT NULL DEFAULT 'planned' CHECK (status IN ('planned', 'in_transit', 'delivered', 'cancelled'))
);

CREATE TABLE midgard.shipment_line (
    shipment_id BIGINT NOT NULL REFERENCES midgard.shipment(id),
    good TEXT NOT NULL REFERENCES midgard.price(good),
    qty DOUBLE PRECISION NOT NULL CHECK (qty > 0),
    valued_mj NUMERIC(20, 6) NOT NULL,
    PRIMARY KEY (shipment_id, good)
);

-- Farming.
CREATE TABLE midgard.plot (
    room_id INTEGER PRIMARY KEY REFERENCES midgard.location(room_id),
    area_m2 DOUBLE PRECISION NOT NULL CHECK (area_m2 > 0),
    steward_party_id INTEGER REFERENCES midgard.party(id)
);

CREATE TABLE midgard.crop_cycle (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    room_id INTEGER NOT NULL REFERENCES midgard.plot(room_id),
    started_at_unix BIGINT NOT NULL,
    harvested_at_unix BIGINT,
    progress_days DOUBLE PRECISION NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'growing' CHECK (status IN ('growing', 'waiting_nutrients', 'harvested', 'failed'))
);

CREATE TABLE midgard.field_input (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    cycle_id BIGINT NOT NULL REFERENCES midgard.crop_cycle(id),
    journal_id BIGINT REFERENCES midgard.journal(id),
    good TEXT NOT NULL REFERENCES midgard.price(good),
    qty DOUBLE PRECISION NOT NULL CHECK (qty > 0),
    applied_at_unix BIGINT NOT NULL
);

CREATE TABLE midgard.harvest (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    cycle_id BIGINT NOT NULL REFERENCES midgard.crop_cycle(id),
    journal_id BIGINT REFERENCES midgard.journal(id),
    vegetables_kg DOUBLE PRECISION NOT NULL CHECK (vegetables_kg >= 0),
    compost_kg DOUBLE PRECISION NOT NULL DEFAULT 0 CHECK (compost_kg >= 0),
    harvested_at_unix BIGINT NOT NULL
);

-- Production orders for station jobs.
CREATE TABLE midgard.production_order (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    job_id INTEGER,
    station_id INTEGER,
    recipe TEXT NOT NULL,
    department_party_id INTEGER REFERENCES midgard.party(id),
    started_at_unix BIGINT,
    finished_at_unix BIGINT,
    energy_mj NUMERIC(20, 6) NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'paused', 'done', 'cancelled'))
);

CREATE TABLE midgard.production_line (
    order_id BIGINT NOT NULL REFERENCES midgard.production_order(id),
    direction TEXT NOT NULL CHECK (direction IN ('input', 'output')),
    good TEXT NOT NULL REFERENCES midgard.price(good),
    qty DOUBLE PRECISION NOT NULL CHECK (qty > 0),
    valued_mj NUMERIC(20, 6) NOT NULL,
    PRIMARY KEY (order_id, direction, good)
);

CREATE TABLE midgard.timesheet (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    crew_party_id INTEGER NOT NULL REFERENCES midgard.party(id),
    department_party_id INTEGER NOT NULL REFERENCES midgard.party(id),
    journal_id BIGINT REFERENCES midgard.journal(id),
    started_at_unix BIGINT NOT NULL,
    ended_at_unix BIGINT NOT NULL,
    hours NUMERIC(12, 4) NOT NULL CHECK (hours > 0),
    wage_mj NUMERIC(20, 6) NOT NULL CHECK (wage_mj >= 0),
    station_id INTEGER
);

CREATE OR REPLACE FUNCTION midgard.assert_journal_balanced()
RETURNS TRIGGER AS $$
DECLARE
    debit NUMERIC(20, 6);
    credit NUMERIC(20, 6);
    seen TEXT;
BEGIN
    -- Deferred row triggers fire once per line. Check each journal once, after
    -- every line in the transaction is already written.
    seen := COALESCE(current_setting('midgard.balanced_journals', true), '');
    IF position(',' || NEW.journal_id::text || ',' IN ',' || seen || ',') > 0 THEN
        RETURN NEW;
    END IF;
    PERFORM set_config(
        'midgard.balanced_journals',
        CASE
            WHEN seen = '' THEN NEW.journal_id::text
            ELSE seen || ',' || NEW.journal_id::text
        END,
        true
    );
    SELECT COALESCE(SUM(debit_mj), 0), COALESCE(SUM(credit_mj), 0)
      INTO debit, credit
      FROM midgard.journal_line
     WHERE journal_id = NEW.journal_id;
    IF debit <> credit THEN
        RAISE EXCEPTION 'journal % is unbalanced: debit % credit %', NEW.journal_id, debit, credit;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE CONSTRAINT TRIGGER journal_line_balanced
    AFTER INSERT OR UPDATE ON midgard.journal_line
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW
    EXECUTE FUNCTION midgard.assert_journal_balanced();

CREATE OR REPLACE FUNCTION midgard.apply_journal_line()
RETURNS TRIGGER AS $$
DECLARE
    acct_class TEXT;
    normal TEXT;
    delta NUMERIC(20, 6);
    new_balance NUMERIC(20, 6);
    facility midgard.credit_facility%ROWTYPE;
BEGIN
    SELECT class, normal_balance INTO acct_class, normal
      FROM midgard.account WHERE id = NEW.account_id;
    IF normal = 'debit' THEN
        delta := NEW.debit_mj - NEW.credit_mj;
    ELSE
        delta := NEW.credit_mj - NEW.debit_mj;
    END IF;
    INSERT INTO midgard.account_balance (account_id, balance_mj, updated_at)
    VALUES (NEW.account_id, delta, NOW())
    ON CONFLICT (account_id) DO UPDATE
      SET balance_mj = midgard.account_balance.balance_mj + EXCLUDED.balance_mj,
          updated_at = NOW()
    RETURNING balance_mj INTO new_balance;

    IF acct_class = 'mutual_credit' THEN
        SELECT * INTO facility FROM midgard.credit_facility WHERE account_id = NEW.account_id;
        IF FOUND THEN
            IF new_balance < -facility.credit_limit_mj THEN
                RAISE EXCEPTION 'account % exceeds credit limit', NEW.account_id;
            END IF;
            IF facility.positive_cap_mj IS NOT NULL AND new_balance > facility.positive_cap_mj THEN
                RAISE EXCEPTION 'account % exceeds positive balance cap', NEW.account_id;
            END IF;
        END IF;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER journal_line_apply_balance
    AFTER INSERT ON midgard.journal_line
    FOR EACH ROW
    EXECUTE FUNCTION midgard.apply_journal_line();

CREATE OR REPLACE FUNCTION midgard.assert_mutual_credit_zero()
RETURNS TRIGGER AS $$
DECLARE
    total NUMERIC(20, 6);
BEGIN
    -- Opening books insert one zero balance per account. Check the ship once
    -- per transaction, after those rows and any journal lines are in place.
    IF current_setting('midgard.mutual_credit_checked', true) = '1' THEN
        RETURN NEW;
    END IF;
    PERFORM set_config('midgard.mutual_credit_checked', '1', true);
    SELECT COALESCE(SUM(b.balance_mj), 0) INTO total
      FROM midgard.account_balance b
      JOIN midgard.account a ON a.id = b.account_id
     WHERE a.class = 'mutual_credit';
    IF total <> 0 THEN
        RAISE EXCEPTION 'mutual credit balances sum to %, not 0', total;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE CONSTRAINT TRIGGER mutual_credit_zero
    AFTER INSERT OR UPDATE ON midgard.account_balance
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW
    EXECUTE FUNCTION midgard.assert_mutual_credit_zero();

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'writer') THEN
        GRANT USAGE ON SCHEMA midgard TO writer;
        GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA midgard TO writer;
        GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA midgard TO writer;
    END IF;
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'timehelm') THEN
        GRANT USAGE ON SCHEMA midgard TO timehelm;
        GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA midgard TO timehelm;
        GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA midgard TO timehelm;
    END IF;
END $$;
