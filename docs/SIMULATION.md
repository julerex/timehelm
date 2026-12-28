# Ship simulation

The world is a `sim::World`. The server loads it from PostgreSQL, advances it, and saves it. The Bevy app only renders snapshots.

Time is 1:1 with the wall clock. The civil clock is Florida time (`America/New_York`), including daylight saving: Eastern Standard Time (UTC−5) or Eastern Daylight Time (UTC−4). `World::step` covers 60 seconds. Minute of day, watches, spoilage at local midnight, and night all use that Florida minute. Night is 22:00 inclusive to 06:00 exclusive. On boot the server calls `catch_up_to` for every missed minute since `last_tick_unix`. The step is deterministic: fixed crew order, no unseeded random numbers, so a day of catch-up matches a day of live steps.

## Hull and decks

The plan follows Icon of the Seas' published size and public deck plans: 365 m overall, 213 ft (65 m) beam. Origin is the aft-starboard corner, outside the hull. +X points forward, +Y points to port. The waterline is a fine bow, a parallel mid-body, and a flat transom with rounded quarters. Decks are 3 m apart. Deck index 0 is the lowest. There is no deck 13, matching the ship, so index 13 is Icon deck 14 and index 19 is Icon deck 20.

Rooms are named rectangles that sit fully on that deck's hull. A shared edge longer than a metre is a door. A corridor is a room. Crew walk the door graph at 1.3 m/s when health is 1 and fatigue is 0 (78 m per step). The pace is that speed times health, clamped from 0 to 1, times a rest factor. The rest factor is one minus fatigue, clamped from 0.2 to 1, so fatigue 1 still walks at a fifth of full pace (15.6 m per step) and health 0 stays still. They aim at the doorway and then into the next room. A stair, which has no shared edge, still aims at the room centre. A berth holds a bed. Living people in the goal room stand on distinct points, and a free bed is used when the berth has one. A head holds a toilet and a shower. Press P in the viewer for the top-down plan.

| Index | Icon deck | What the plan contributes |
| --- | --- | --- |
| 0 | (below the guest plans) | Gas generator hall, switchgear, gas plant space |
| 1 | (below the guest plans) | Desalination, wastewater and incinerator, water, recycling, carpentry, metal shop, sewing, laundry, crew mess |
| 2 | 2 Gangway | Gangway alleys, cold and dry stores, timber and metal stores |
| 3 | 3 | Hospital: 24/7 emergency centre, five operating theatres, pathology, radiography, medical center, 100 ward beds |
| 4 | 4 | Main dining aft, galley, bakery, Casino Royale, Music Hall, Royal Theater forward, cabins |
| 5 | 5 | Royal Promenade, no cabins, Sorrento's, aft dining |
| 6 | 6 | Royal Promenade, Giovanni's, Adventure Ocean aft, no cabins |
| 7 | 7 | Surfside Eatery and Water's Edge aft, cabins forward |
| 8 | 8 | Central Park (hydroponics beds and paths), Chops Grille, Izumi, Park Cafe, cabins |
| 9–11 | 9–11 | Cabin decks, open over Central Park |
| 12 | 12 | Cabins, Vitality Spa, bridge forward |
| 13 | 14 | Cabins, Vitality Spa, The Overlook forward. The park is still open |
| 14 | 15 | The Hideaway aft, Windjammer midship, AquaDome Market forward. Solid plate |
| 15 | 16 | Category 6, Coastal Kitchen, suites forward |
| 16 | 17 | Cloud 17, sports court, Coastal Kitchen, suites |
| 17–18 | 18–19 | The Grove forward, plus an aft slide-tower island |
| 19 | 20 | Category 6 slide tops, aft only |

Aft and forward atria are the stairs. Side alleys run the stateroom bands on decks 0–16.

The public plans and the sim disagree where a rectangle, one room kind, or an adjacent-deck stair cannot say what the ship does:

- Decks 0 and 1 are not on the guest plans. The gas-generator hall, switchgear, and tank space sit low, in the machinery band. The six engine rooms, the LNG tanks, and the switchgear now feed the hotel plant described under Power, water, and waste. Wastewater tanks and an incinerator share the waste room on deck 1. Carpentry, the metal shop, sewing, and laundry are the deck 1 workshops, also below the guest plans.
- Lifeboats hang on the shell of Icon deck 6 (the Royal Promenade, sim index 6), seventeen bays. They are scenery, not rooms, because a room has to sit inside the hull.
- Icon has 2,805 staterooms. The sim places 3.0 m wide cabins on the Icon bands: balcony interior 18.9 m², balcony 4.6 m², park cabin 17.4 m², inside 14.5 m², ocean view 17.4 m². A 0.12 m gap between cabins is a bulkhead, not a door. An en-suite bath is its own Head room, because a room has one kind. The generated ship holds 2,724 berths. The remaining gap to 2,805 is the hull and the Central Park opening: the parallel mid-body fits about 80 balcony cabins per side at 3.0 m, and the 25 m park hole leaves room for one park-cabin row per side, not a second interior row beside the park.
- Casino Royale, the Royal Theater, Music Hall, Absolute Zero, the ice rink, the spa, and the sports court have no room kinds. They keep the real footprint as a named corridor, restaurant, bakery, mess, hydroponics plot, or the bridge. Absolute Zero is not separate from the aft dining room. Fishing is required by the crew rules and is a small starboard room on deck 7; Icon has no fishing venue.
- Pools and the waterpark are scenery on the rooms that already occupy those footprints. Hideaway Pool is aft on Icon deck 15. Water's Edge is the family pool on Icon deck 7. Royal Bay is the starboard side of the Windjammer footprint on Icon deck 15, because that rectangle is also the restaurant. Cloud 17's pool is on Icon deck 17. Category 6 (Icon decks 16 and 20, plus the slide-tower landings) has a splash basin and three flumes. The Cove, the whirlpools, FlowRider, and the mini golf are not separate rooms.
- Central Park on Icon deck 8 is planted with trees, which is where the public plan puts the garden. Icon decks 18 and 19 are the Grove suite sun deck. The starboard half of those rooms is also planted, so half of that top sun deck reads as a park. On the real ship those decks are suite loungers, and deck 20 is only the slide tops, which is too small to hold the park.
- Central Park is a hole on indices 9–13 (Icon decks 9–12 and 14). Deck 8 is the park floor. Index 14 (Icon 15) is a solid plate over that hole. The real park is still open air beside the pools; the sim cannot leave a deck open to the sky and still walk on it.
- Indices 17 and 18 (Icon 18 and 19) add a disconnected aft island so the deck 20 slides can meet a stair on the deck below. Stairs only join adjacent decks that share a footprint. That island is not guest deck.
- Crown's Edge, the running track, escalators, and curved rooms are not in the model. The perimeter passages on decks 5 and 6 stand in for the promenade edge.

`RoomKind` is an exhaustive enum: corridor, stair, berth, head, hydroponics, fishing, cold store, dry store, galley, bakery, restaurant, mess, desalination, water store, waste treatment, recycling, carpentry, sewing, metalwork, laundry, timber store, metal store, clinic, infirmary, emergency, operating theatre, pathology, radiography, engineering, electrical, fuel store, bridge.

Deck 3 is the ship hospital. The emergency centre, the medical center, and the hospital rooms treat patients. Twenty infirmary wards hold five beds each, 100 beds in all. Those ward beds are hospital beds, not passenger berths. Operating theatres, the pathology lab, and the radiography rooms (X-ray, ultrasound, MRI, and CT) are walkable rooms on the same door graph. The galley, bakery, Music Hall, and the deck 3 dining room moved to deck 4. Casino Royale stays on deck 4 in a shorter amidships footprint.

## Crew

Ten thousand people are seeded from a stored seed: the original 80 named crew, then passengers `Passenger 0080` through `Passenger 9999`. The Icon cabin plan still has 2,724 berths, so up to four people share a cabin. That is enough beds for everyone to sleep at Florida night. A saved world whose roster is not 10,000 people is generated again from the stored seed. Departments and counts for the 80 crew:

| Department | People |
| --- | --- |
| Engineering | 6 |
| Water | 4 |
| Waste | 4 |
| Galley | 6 |
| Bakery | 4 |
| Service | 8 |
| Hydroponics | 10 |
| Fishing | 4 |
| Clinic | 6 |
| Carpentry | 4 |
| Metalwork | 4 |
| Sewing | 4 |
| Laundry | 3 |
| Bridge | 4 |
| Relief | 9 |

Health at or below 0 is death. The body stays in the crew list, in the room and at the coordinates where they fell. A dead person does not eat, drink, walk, or fish, and does not staff a station or a room. The clinic does not raise that health and does not spend medical supplies on the body.

A watch is 8 hours. Within a department, crew member `n` (counting from 0) has offset `(n mod 3) * 480` minutes, so three watches cover the day. A department of three or more has someone on shift at minutes 0, 480, and 960. Passengers have no station. During Florida night nobody is on duty except the clinic: every other living person goes to their assigned cabin and sleeps there, unless health, thirst, or hunger pulls them away first. An on-shift medic stays on the hospital watch through the night so the emergency centre can treat.

Health below 0.55 sends a living person to the nearest clinic or emergency centre. Otherwise thirst above 0.7 sends them to the nearest water store. Otherwise hunger above 0.7 sends them to the nearest mess, restaurant, or galley that holds at least one 0.45 kg meal, or to the nearest mess when no portion is on board. Nearest is door-graph distance, and a tie keeps the lower room id. Otherwise, on shift, they walk to their assigned station. Off shift, fatigue above 0.6 sends them to a head, and a person already in a head goes to their berth. When hunger and fatigue are both at most 0.6 and companionship is above 0.6, they go to a mess or restaurant that already holds another living person. If every mess and restaurant is empty, they go to an empty one. Otherwise they go to a mess or restaurant. During Florida day, a living person already in that mess or restaurant walks to another stand spot in the same room, unless they are on duty, eating, or being treated. At night they stay in the berth.

Each minute, a living person's hunger and thirst rise by `1/1440` (capped at 1.5). Fatigue rises by `1/480` on shift and falls by `1/480` while sleeping in a berth. Companionship above 0.8 halves that sleep recovery. Companionship starts at 0.5. A living person who is alone among living people gains `1/1440` each minute, capped at 1.5. Sharing a room with another living person removes `1/480` each minute, floored at 0. Health at or below 0 is not company, and that person's companionship stays put. Health falls slowly when hunger exceeds 0.85 or thirst exceeds 0.85.

A living person eats in a mess, restaurant, or galley when hunger is at least 0.5. A meal from that room is 0.45 kg and relieves hunger by 0.4. When that room has no meal portion, they eat 0.25 kg of bread from the room, otherwise 0.20 kg of fish, otherwise 0.20 kg of vegetables. Fish and vegetables come from that room or a cold store. Each of those bites relieves hunger by 0.25. Drinking requires thirst of at least 0.35 while standing in a water store. It takes 0.12 L from that room and relieves thirst by 0.3. That drink returns as 0.12 L of wastewater in the treatment room. Cabin air above 27 °C or below 18 °C adds another `0.5/480` fatigue on watch, slows walking and station work to 85 percent, and cuts a fisher's catch by the same factor. When wastewater exceeds the 4 000 000 L holding capacity, or cabin air is above 29 °C, a deterministic hash of the seed, the minute, and the crew id sickens about one living person in 500 each minute and takes 0.01 health. A clinic or the emergency centre treats a living patient only when health is below 0.55 and a living on-shift medic is in that same room. Treatment consumes 0.02 kg of medical supplies and restores 0.05 health. The emergency centre keeps that rule through Florida night. The infirmary wards, operating theatres, pathology lab, and radiography rooms do not treat, and nothing manufactures medicine. Medical supplies still sit in the first clinic, and the Monday tender still lands 50 kg there. Island clinics stay on the island books.

## Goods and recipes

Quantities are kilograms. Litres of water are treated as kilograms. Environmental sources (seawater) are not taken from a tank. Environmental sinks (brine, vapor, process loss) are not stored. Wastewater stays aboard until the treatment plant discharges it. LNG is stored in the fuel rooms.

Recipes are fixed data in `sim::recipes`. A job consumes its inputs when it starts. Elapsed time increases only while a living on-shift assignee is in the station room and the station receives power. An empty room pauses the job and keeps the elapsed time it already has. One living on-shift assignee whose skill matches the recipe adds 60 seconds times the power fraction. A living on-shift assignee whose skill does not match adds half of that. Fatigue of 1 halves that person's share, and health below 0.55 halves it again. Cabin air outside 18–27 °C multiplies that share by 0.85. A workshop batch (`SpinCloth`, `SewGarment`, `SawPlanks`, `RepairTools`, `RecycleMetal`, `ForgeFitting`, `WashClothes`) also runs at half rate while ship tool stock is below 5 kg, and finishing that batch wears 0.02 kg of tools into scrap in the metal store. `CookMeal` and `BakeBread` set those people to cooking. Every other staffed recipe sets them to working.

Skill matches the recipe as follows. `BakeBread` matches Baking. `CookMeal` matches Cooking. `Desalinate`, `RecycleMetal`, and `CompostNutrients` match Engineering. `SpinCloth` and `SewGarment` match Sewing. `SawPlanks` and `RepairTools` match Carpentry. `ForgeFitting` matches Metalwork. `WashClothes` matches General.

The published bakery, galley, and compost batches stay 1.40 kg of bread, 0.55 kg of meal, and 0.55 kg of nutrients. Those three recipes multiply inputs, outputs, and energy by the food-plant scale, the same way desalination keeps its published batch and multiplies the plant.

One batch:

| Recipe | Station | Time | Energy | Balance |
| --- | --- | --- | --- | --- |
| Bake bread | Bakery | 3.5 h | 2.0 kWh | 1.00 flour + 0.60 water + 0.02 salt + 0.01 yeast = 1.40 bread + 0.23 vapor |
| Cook meal | Galley | 30 min | 0.6 kWh | 0.25 bread + 0.20 vegetables + 0.15 fish + 0.05 water = 0.55 meal + 0.10 compost |
| Desalinate | Desalination | 30 min | 1.575 kWh | 1000 L seawater = 450 L fresh + 550 L brine (3.5 kWh per m³ fresh) |
| Spin cloth | Sewing | 2 h | 0.4 kWh | 1.00 fibre = 0.92 cloth + 0.08 scrap |
| Sew garment | Sewing | 4 h | 0.2 kWh | 1.20 cloth = 1.05 garment + 0.15 scrap |
| Saw planks | Carpentry | 1 h | 0.3 kWh | 2.00 timber = 1.70 planks + 0.30 compost |
| Repair tools | Carpentry | 2 h | 0.4 kWh | 0.30 planks + 0.10 metal = 0.40 tools |
| Recycle metal | Recycling | 3 h | 1.5 kWh | 1.00 scrap = 0.90 metal + 0.10 process loss |
| Forge fitting | Metalwork | 2 h | 0.8 kWh | 0.50 metal = 0.45 tools + 0.05 scrap |
| Compost nutrients | Waste treatment | 2 h | 0.1 kWh | 1.00 compost = 0.55 nutrients + 0.45 process loss |
| Wash clothes | Laundry | 1 h | 0.3 kWh | 8 L water + 1 garment = 1 garment + 8 L wastewater |

Output is added to the station room. Cook meal output, the meal and the compost, is added to the first mess.

Hydroponics is not a job. Each crop room advances `1/1440` of a day per minute, times the power fraction and the HVAC fraction, and only while a living hydroponics crew member is in the room on shift. Irrigation takes 3 L per m² per day from ship water while the crop is staffed and powered. A crop that cannot get its full irrigation leaves the remaining water and does not advance that minute. Each missed irrigated minute adds `1/1440` day of stress, and a watered staffed minute removes the same amount. After two days of stress the crop also loses `1/1440` day of progress each dry minute. The cycle is 28 days. Harvest is 0.12 kg of vegetables per m², times `1 - 0.30 * min(stress, 2) / 2`, plus compost equal to 25% of that yield, and it consumes 0.01 kg of nutrients per m². If nutrients are short, the crop waits at day 28. Light and air remain inflows, so crop mass is not a closed balance. The published harvest stays 0.12 kg per m². The ship multiplies that harvest, the matching nutrient use, and the compost by the food-plant scale so daytime crops help feed 10,000 people. Harvested vegetables go to the cold store, the same place fishing lands its catch, so a diner can eat them after bread is gone. Compost stays in the crop room. A finished harvest clears that plot's stress.

Fishing adds 8 kg per living on-shift fisher per day into the cold store, and only while that person is in the fishing room. Fatigue of 1 halves that fisher's share. Cabin air outside 18–27 °C cuts the catch to 85 percent. A dead fisher adds nothing. That catch is a renewable inflow. The published catch stays 8 kg. The ship multiplies it by the same food-plant scale.

Once a day, at minute 0, 0.2% of stored garments become scrap. At that same minute, food stored outside a cold store spoils: meals lose 4 percent, bread and fish lose 3 percent, and vegetables lose 2 percent. The spoiled kilograms become compost in the waste room. Cold-store quantities stay put while the hotel refrigeration load is fully served. If that load is short, cold stores spoil at those same rates. The LNG tanks also lose 0.05 percent of their contents to boil-off at that minute.

The opening food stores cover about ten days of the fallback diet for 10,000 people: 30 000 kg flour, 40 000 kg vegetables, 25 000 kg fish, 5 000 kg bread, 8 000 kg meals split across the messes, plus 600 kg salt, 300 kg yeast, and 80 kg medical supplies. Water, LNG, timber, and metal stay at the previous hotel scale: 3 750 000 L water, 614 000 kg LNG, 2500 kg timber, 900 kg metal, plus fibre, cloth, garments, planks, tools, scrap, nutrients, and compost. Water is renewed by desalination. Food, LNG, timber, and metal are provisioned by the weekly tender from the island below. Hydroponics, fishing, the bakery, and the galley remain a supplement. The food-plant scale is set so staffed daytime hydroponics and fishing cover 20 percent of people × 0.8 kg of fish or vegetables, with a quarter extra. That 0.8 kg is four 0.20 kg bites, each relieving 0.25 hunger. Watch hours count only minutes outside Florida night, so the four fishers contribute 18 hours. Food days are edible kilograms (meals, bread, vegetables, and fish) divided by people × 0.6. Water days are litres divided by people × 253, the 250 L hotel draw plus the 3 L drinking allowance.

## Hotel cash, prices, and the weekly tender

The ship keeps one hotel account in dollars. A new world opens with $8 000 000. Wholesale prices are fixed: flour $0.55/kg, vegetables $2.20/kg, fish $8.00/kg, salt $0.40/kg, yeast $6.00/kg, medical supplies $80/kg, fibre $2.00/kg, LNG $0.70/kg. Other goods keep a published price for the same ledger. The tender still invoices those wholesale dollars. Inside the ship, Midgard catalog megajoules rise with a scarcity index. That index is 1 while food days are at least 3, water days are at least 2, and LNG covers at least 3 days of hotel load plus station keeping. Short food, water, or fuel lifts the index toward 3, and each catalog price is multiplied by it. After each saved minute the server writes the live stocks into `midgard.inventory_balance` at those scarcity prices, and drops rows whose quantity has reached zero. After Florida midnight it posts closed-day LNG burn as an energy journal: debit ship energy expense, credit ship inventory, valued at the LNG catalog price times scarcity. Opening books capitalized LNG in inventory, so the burn credits that same asset. Catch-up that crosses more than one midnight keeps every closed day's burn until that journal posts, and the journal runs once per Florida day. The journal and the clear of that unposted burn commit together, so a stop between the books and the world save cannot journal the same kilograms again. Named-crew labor hours are the minutes those 80 people stood on their assigned station. The HUD shows yesterday's hours after midnight, including a zero-hour day, and today's hours so far before the first midnight. Mutual-credit wallets are not paid from that labor count: a department credit line cannot carry a full payroll.

At Florida midnight the hotel settles the day. Each living passenger credits a $150 fare plus $70 of onboard spend. Onboard spend is multiplied by hotel quality. Quality is 1 when food days are at least 3, water days are at least 2, and the main plant is online. Food days below 3, water days below 2, or the emergency bus each cut that factor, floored at 0.25 per stores term and 0.5 for emergency power. Wastewater above 4 000 000 L multiplies quality by 0.7. Cabin air outside 18–27 °C multiplies it by 0.8. Those cuts can take quality below the stores-and-power floor. Each living named crew member is paid a $140 wage. Passengers are ids 80 through 9999. The 80 named crew are ids 0 through 79.

A boat tender comes alongside every Florida Monday at 08:00. It is the provisioning event. The weekly order for 10,000 people is 28 000 kg vegetables into the cold store, 21 000 kg flour plus salt, yeast, and fibre into the dry store, 50 kg medical supplies into the clinic, up to 520 000 kg LNG into the fuel store, capped by tank room under 614 000 kg, 1 500 kg timber into the timber store, and 800 kg metal into the metal store. The tender does not order fish. The island has no fishery, and the ship's own fishing room lands the catch that ship meals use. A staffed week burns about 452 t of LNG on the hotel plant, plus station keeping and tank boil-off, so the 520 t bunker still covers the week with a margin and the tanks refill instead of trending empty. The boat loads those goods from island stores and warehouses. The invoice is paid from hotel cash to the island at the wholesale prices. If cash covers only part of the invoice, every line is delivered at that same fraction. If cash is zero or negative, the tender leaves with nothing. If an island stock is short, that line is cut to what the island still holds. Between Mondays the stores fall as people eat, bake, and cook. When food days drop below 3 at midnight, the ship logs that the stores are low. Onboard production can still add vegetables, fish, bread, and meals, and it does not replace the Monday delivery.

A save from before `world_meta.economy_json` loads as an empty account. The server seeds the opening cash and treats the current Florida week as already provisioned, unless the save is still Monday before 08:00, in which case that morning's tender still arrives. A saved roster that is not 10,000 people is still regenerated from the stored seed.

## Power, water, and waste

The main plant is six dual-fuel sets in the engine rooms: three at 16 030 kW and three at 13 740 kW, 89 310 kW installed. The two LNG tanks start at 307 t each and together hold 614 000 kg. Each minute the plant starts enough sets to cover the hotel load plus 15 percent spinning reserve, and it burns 0.155 kg of LNG per kWh served. Fresh-water tanks hold 5 000 000 L. A fill that would pass either cap stays in the source room or is refused. A 90 kW solar array stays on the hotel bus as auxiliary power. If the tanks are empty, or the switchgear is down, the main sets stop and an 800 kW emergency bus plus solar carries clinic, HVAC, and hotel first.

`allocate_power` serves lower `PowerClass` values first:

1. Clinic (plus a 0.03 kWh/min base load)
2. HVAC (420 kW plus 1.2 kW per living person, plus 40 kW of heat from each online engine set)
3. Galley
4. Bakery
5. Hotel (lighting, refrigeration, water pumps, the waste plant, and 400 kW of station keeping on the pods and thrusters)
6. Essential workshops
7. Desalination
8. Hydroponics (0.0008 kWh per m² per minute, about 48 W/m²)

Hotel water use is 250 L per living person per day, drawn after drinking. All of that draw becomes wastewater in the treatment room, and each 0.12 L drink does the same. Laundry wastewater is collected there too. A staffed, powered plant treats 80 L per minute, times the water-plant scale, and discharges the treated water. Fresh water made in a desalination room stays in that room until it is pumped to the first water store at up to 2 000 L per minute, times that same scale, while the hotel pumps have power and the tanks have room under 5 000 000 L. Water still in the desalination room does not count against the tank cap. People still drink only from a water store. Cabin air starts at 22 °C. A fully served HVAC plant pulls the cabins toward that setpoint. A short HVAC bus lets cabin air rise toward Florida outdoor air at 29 °C, faster when more people and online engines are adding heat.

The published desalination batch stays 1 000 L seawater to 450 L fresh water in 30 minutes, at 3.5 kWh per m³. One desalination room has to replace hotel water for 10,000 people during the 16-hour Florida day, because the watch sleeps from 22:00 to 06:00. The plant therefore multiplies each batch, its energy, the transfer rate, and the treatment rate by that scale, with a quarter extra so walks to the plant do not drain the store.

These hotel loads use the living people on this world. Ten thousand people aboard raise HVAC, hotel power, water, and sewage.

A set, the switchgear, or the HVAC plant can trip on a deterministic hash of the seed and the minute, about once in two weeks per item. A tripped engine stays down until an engineering crew member who is on duty stands in that engine room for 30 minutes. Each of those minutes consumes `0.40/30` kg of tools and `0.80/30` kg of metal. Worn tools become scrap. Repair pauses when either stock is short. On duty means a station, a watch, and a Florida minute outside night. Switchgear recovers when an on-duty engineering watch is in an electrical room. HVAC recovers when an on-duty engineering watch is in machinery or switchgear. Night leaves those repairs stopped.

A job asks for `energy_kwh * 60 / duration` only when it is already running, or when a living on-shift assignee is in the room and its inputs are in stock. Progress equals 60 seconds times the fraction of requested power it received, times the staff rate in Goods and recipes. Hydroponic lights therefore drop before the clinic, HVAC, and the galley.

## Supply island

A 10 km by 10 km island sits 25 km to port of the ship centre. Origin is the island's aft-starboard corner in the same metre frame as the hull. The island holds 10,000 people. Together with the ship that is 20,000 people. Islanders eat 0.40 kg flour and 0.40 kg vegetables a day, food the island farms can grow, and they draw the same 253 L of water as a person aboard.

The island has no mine, oil field, or metal ore. Local resources are healthy soil, some trees, a granite quarry, and Mediterranean rainfall of 600 mm a year. Cisterns catch 8 percent of that rain, about 13.2 million litres a day, which covers hotel water for 20,000 people. Grain, vegetables, and flax grow on 1,200 ha, 400 ha, and 200 ha. A 500 ha woodland grows timber and caps the daily cut at 2,500 kg. The quarry cuts up to 20,000 kg of granite a day from a finite reserve. None of those flows create iron, rare earth metals, copper, medical chemicals, salt, yeast, or LNG.

Farms and factories are sized for the combined 20,000 people. Daily production is about 14,400 kg flour and 24,000 kg vegetables, which is more than the 16,000 kg fallback diet. The mill, bakery, textile shops, sawmill, and foundry turn those crops, timber, and warehouse iron into flour already counted as grain, bread, cloth, garments, planks, metal, and tools. The foundry draws 400 kg of warehouse iron a day and makes 360 kg of metal. Tools also draw 8 kg of rare earths and 40 kg of copper a day. Clinics draw 20 kg of medical chemicals a day and leave the 50 kg Monday tender reserve. The bakery draws warehouse salt and yeast and leaves the weekly tender reserve of 400 kg salt and 200 kg yeast. The island cannot refine LNG; the warehouse is the only fuel store for the ship's Monday bunker.

Opening warehouses hold 180 days of those imported goods, including weekly tender draws: 72,000 kg iron, 1,440 kg rare earth metals, 7,200 kg copper, about 4,886 kg medical chemicals, about 13,371,429 kg LNG, about 17,486 kg salt, and about 8,743 kg yeast. Opening island stores hold 14 days of combined food and 20 days of combined water. A 90-day run of island production, island meals, ship meals, and the Monday tender keeps both populations fed and watered while the warehouses fall and stay above zero. After the warehouses empty, metalwork, medicine, bakery salt and yeast, and LNG bunkering stop. Food, water, timber, granite, and fibre can continue from local land, rain, and trees.

Island people are an aggregate roster, not a second 10,000-person walk graph. The 3D view draws the island, farm plots, factories, warehouses, the quarry, a town, trees, and 200 markers for the living population. G goto can jump to Island, Island farms, Island factories, Island warehouses, Island quarry, and Island town. The plan view stays framed on the ship. What is still missing is a walkable island interior, island power plant trips, and a return cargo of ship scrap.

A save from before `world_meta.island_json` loads as an empty island, and the server seeds the opening island described here.

## Authority

```rust
pub enum Role {
    Viewer,
}

pub enum Command {
    SetStationRecipe { station: u32, recipe: u16 },
}

pub fn authorize(role: Role, command: &Command) -> Result<(), ViewOnly> {
    match (role, command) {
        (Role::Viewer, Command::SetStationRecipe { .. }) => Err(ViewOnly),
    }
}
```

The WebSocket accepts a `command` message and always answers `command_rejected` for the current role. Stations already store a recipe id. The viewer registers an `Interact` action in leafwing and leaves it unbound, so a later participant role can enable it without a new input stack.

There is no participant role yet. `authorize` has nowhere to return `Ok(())`.

## Persistence

`server/migrations` creates `world_meta`, `decks`, `rooms`, `doors`, `stations`, `crew`, `stocks`, `jobs`, and `crops`. `0002_companionship.sql` adds `crew.companionship` as `DOUBLE PRECISION NOT NULL DEFAULT 0.5`. `0004_support_plant.sql` adds `world_meta.support_json`. A save from before that column loads as an empty plant, and the server rebuilds the six engines from the machinery rooms and restores the LNG endowment if that stock is missing. `0005_hotel_economy.sql` adds `world_meta.economy_json`. A save from before that column loads as an empty account, and the server seeds the opening cash as described under Hotel cash, prices, and the weekly tender. `0006_midgard.sql` creates the `midgard` schema: mutual-credit accounts in megajoules, a double-entry journal, insurance, logistics, farming, and production tables. One megajoule is 4 US cents. `0007_island.sql` adds `world_meta.island_json`. A save from before that column loads as an empty island, and the server seeds the supply island. Cabin temperature, crop stress, labor hours, LNG burn, and the scarcity index live in `world_meta.support_json`. A save from before those fields loads cabin air as 0 and the server hydrates 22 °C, empty crop stress, and a scarcity index of 1. Older `players`, `entities`, and `game_state` tables are left in place and unused. The API crew object does not include companionship.

The server applies migrations on startup when the database user can create tables. When `_sqlx_migrations` already matches this binary, startup skips DDL. It then loads the world or seeds it, catches up, and saves. It writes again at each minute boundary and on shutdown. A save upserts each table and deletes only rows whose keys left the world. Unchanged rows stay in place. Polygons are JSON. Enums are serde snake_case strings.

## Messages

`/ws` and `GET /api/world` use the same JSON shapes (`type` tag, snake_case):

- `snapshot` — rooms and polygons, plus crew, stocks, totals, power, the island, and the Florida clock. Totals include hotel cash, days until the next Monday tender, island living, warehouse iron, cabin temperature, wastewater litres, the scarcity index, labor hours, and LNG kilograms. Sent once on connect.
- `delta` — Florida clock, crew, stocks, totals, power, and the island. Sent when a minute step commits.
- `unavailable` — persistence is missing or failed. No world is attached.
- `command_rejected` — the answer to a client `command`.

The viewer keeps the snapshot and patches it with deltas. Crew glide between the positions in successive deltas. Recipes do not run on the client.
