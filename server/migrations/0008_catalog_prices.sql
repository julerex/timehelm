-- Catalog prices in US dollars and megajoules. 1 MJ = 4 US cents.
-- Fresh water and desalinated water are unpriced and leave the catalog.
-- Scarcity no longer rewrites these rows.

ALTER TABLE midgard.price
    ADD COLUMN IF NOT EXISTS usd_per_unit NUMERIC(20, 6) NOT NULL DEFAULT 0
        CHECK (usd_per_unit >= 0);

DELETE FROM midgard.inventory_balance WHERE good = 'water_l';
DELETE FROM midgard.shipment_line WHERE good = 'water_l';
DELETE FROM midgard.field_input WHERE good = 'water_l';
DELETE FROM midgard.production_line WHERE good = 'water_l';
DELETE FROM midgard.price WHERE good = 'water_l';

UPDATE midgard.price SET
    usd_per_unit = CASE good
        WHEN 'flour_kg' THEN 1.05
        WHEN 'salt_kg' THEN 2.47
        WHEN 'yeast_kg' THEN 56.44
        WHEN 'bread_kg' THEN 3.89
        WHEN 'vegetables_kg' THEN 2.87
        WHEN 'fish_kg' THEN 22.69
        WHEN 'meal_kg' THEN 9.00
        WHEN 'fibre_kg' THEN 2.00
        WHEN 'cloth_kg' THEN 4.00
        WHEN 'garment_kg' THEN 12.00
        WHEN 'timber_kg' THEN 0.80
        WHEN 'plank_kg' THEN 1.10
        WHEN 'metal_kg' THEN 1.50
        WHEN 'scrap_kg' THEN 0.20
        WHEN 'tool_kg' THEN 8.00
        WHEN 'medical_kg' THEN 80.00
        WHEN 'nutrient_kg' THEN 1.40
        WHEN 'compost_kg' THEN 0.05
        WHEN 'lng_kg' THEN 0.82
        WHEN 'wastewater_l' THEN 0
        WHEN 'seawater_l' THEN 0
        WHEN 'brine_l' THEN 0
        WHEN 'water_vapor_kg' THEN 0
        WHEN 'process_loss_kg' THEN 0
        ELSE usd_per_unit
    END,
    mj_per_unit = CASE good
        WHEN 'flour_kg' THEN 26.25
        WHEN 'salt_kg' THEN 61.75
        WHEN 'yeast_kg' THEN 1411.00
        WHEN 'bread_kg' THEN 97.25
        WHEN 'vegetables_kg' THEN 71.75
        WHEN 'fish_kg' THEN 567.25
        WHEN 'meal_kg' THEN 225.00
        WHEN 'fibre_kg' THEN 50.00
        WHEN 'cloth_kg' THEN 100.00
        WHEN 'garment_kg' THEN 300.00
        WHEN 'timber_kg' THEN 20.00
        WHEN 'plank_kg' THEN 27.50
        WHEN 'metal_kg' THEN 37.50
        WHEN 'scrap_kg' THEN 5.00
        WHEN 'tool_kg' THEN 200.00
        WHEN 'medical_kg' THEN 2000.00
        WHEN 'nutrient_kg' THEN 35.00
        WHEN 'compost_kg' THEN 1.25
        WHEN 'lng_kg' THEN 20.50
        WHEN 'wastewater_l' THEN 0
        WHEN 'seawater_l' THEN 0
        WHEN 'brine_l' THEN 0
        WHEN 'water_vapor_kg' THEN 0
        WHEN 'process_loss_kg' THEN 0
        ELSE mj_per_unit
    END,
    basis = CASE good
        WHEN 'flour_kg' THEN 'BLS South Nov 2026 flour $0.477/lb'
        WHEN 'salt_kg' THEN 'grocery salt $0.07/oz'
        WHEN 'yeast_kg' THEN 'Publix Florida Fleischmann instant yeast $1.60/oz'
        WHEN 'bread_kg' THEN 'BLS South Nov 2026 white bread $1.765/lb'
        WHEN 'vegetables_kg' THEN 'BLS South Nov 2026 potatoes, tomatoes, bananas'
        WHEN 'fish_kg' THEN 'Publix Florida tilapia $10.29/lb'
        WHEN 'meal_kg' THEN 'cooked meal from Florida grocery ingredients'
        WHEN 'lng_kg' THEN 'US SE Coast delivered LNG bunker $17.36/MMBtu on 24 Dec 2026'
        WHEN 'wastewater_l' THEN 'unpriced process water'
        ELSE basis
    END;

INSERT INTO midgard.price (good, mj_per_unit, usd_per_unit, unit, basis) VALUES
    ('iron_kg', 11.25, 0.45, 'kg', 'published warehouse price'),
    ('rare_earth_kg', 1000.00, 40.00, 'kg', 'published warehouse price'),
    ('copper_kg', 200.00, 8.00, 'kg', 'published warehouse price'),
    ('granite_kg', 2.00, 0.08, 'kg', 'published warehouse price'),
    ('soap_kg', 143.75, 5.75, 'kg', 'South Florida Walmart body wash $0.17/fl oz'),
    ('shampoo_kg', 279.00, 11.16, 'kg', 'South Florida Walmart Dove shampoo $0.33/fl oz'),
    ('toothpaste_kg', 555.50, 22.22, 'kg', 'South Florida Publix Colgate $0.63/oz'),
    ('deodorant_kg', 234.50, 9.38, 'kg', 'Walmart Old Spice $0.266/oz'),
    ('toilet_paper_kg', 39.50, 1.58, 'kg', 'South Florida Walmart Great Value $9.48 / 12 rolls'),
    ('tissue_kg', 339.75, 13.59, 'kg', 'Walmart Kleenex 120 ct $2.12'),
    ('paper_towel_kg', 180.50, 7.22, 'kg', 'South Florida Walmart Sparkle $3.97 / 220 sheets'),
    ('laundry_detergent_kg', 107.75, 4.31, 'kg', 'South Florida Walmart Gain $4.97 / 39 fl oz'),
    ('dish_soap_kg', 110.00, 4.40, 'kg', 'South Florida Walmart Palmolive $0.13/fl oz'),
    ('cleaner_kg', 175.25, 7.01, 'kg', 'Publix Clorox all-purpose $6.63 / 32 fl oz'),
    ('trash_bag_kg', 150.00, 6.00, 'kg', 'South Florida Walmart 13 gal bags $0.12 each'),
    ('towel_kg', 272.75, 10.91, 'kg', 'household bath towel about $6 / 0.55 kg')
ON CONFLICT (good) DO UPDATE
  SET mj_per_unit = EXCLUDED.mj_per_unit,
      usd_per_unit = EXCLUDED.usd_per_unit,
      unit = EXCLUDED.unit,
      basis = EXCLUDED.basis;
