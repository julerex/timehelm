# Time Helm

Time Helm is a persistent simulation of a self-sustaining community ship.

The ship is a set of rooms on a 365 m × 65 m hull shaped like Icon of the Seas, not a lattice of 1 m cells. Public deck plans set where the cabins, promenade, park, theaters, pools, and waterpark sit. Workshops, the gas-generator hall, and waste treatment are below those plans. Ten thousand people are aboard: 80 named crew work watches, and the rest are passengers. Up to four people share a cabin so everyone can sleep at Florida night. The crew walk between rooms and run the hotel economy: bread, meals, fresh water, crops, fishing, cloth, timber, metal, a deck-wide hospital, hotel cash, and a weekly boat tender that brings food. Solar power is a fixed average. When it runs short, grow lights and desalination throttle before the galley and the clinic.

Time runs at **1 real second = 1 sim second**. The server keeps the world in PostgreSQL and catches up any missed minutes when it starts, including while nobody is watching. The Bevy client is a viewer. It can orbit the ship, change decks, read the keymap, open help, and goto a named location. It cannot change crew, stocks, or recipes. The command path is in place so a later participant role can be added without a second world model.

Fidelity here means conserved masses, real durations, and labour. The picture stays low-poly.

Production: https://timehelm.net/

## Run

Requirements: Rust 1.92, the `wasm32-unknown-unknown` target, `wasm-bindgen-cli` 0.2.130, and PostgreSQL.

```bash
# server/.env
DATABASE_URL=postgresql://postgres:password@localhost:5432/timehelm
```

```bash
make run-ship
```

Open http://localhost:8080/ . The root redirects to `/3d/`. `/2d` and `/seacells` redirect there as well.

Without `DATABASE_URL` the server still starts and the viewer says the world is unavailable. It does not invent an unsaved ship.

Native window, talking to the same server:

```bash
make run-ship-native
```

## Look around

| Action | Binding |
| --- | --- |
| Pan | W A S D |
| Orbit | Q / E, or right-drag |
| Pitch | R / F |
| Lift | C / V |
| Dolly | Z / X, or the scroll wheel |
| Beacon | T |
| Pan with the mouse | Middle-drag |
| Deck | Page Up / Page Down |
| Plan | P |
| Keymap | K |
| Help | H |
| Goto | G |

Interaction is listed in the keymap and is not available to viewers.

Page Up and Page Down change which deck is cut away. They leave the camera at the same height above the sea. Keyboard pan moves at 100 m/s. R raises the camera's pitch and F lowers it. C raises the camera and V lowers it. T flashes a red beacon at the camera target for two seconds. H opens the help page. G opens goto: type a named room or deck, pick a suggestion, and press Enter to move the camera target there.

The top bar shows the simulation clock in Florida time (`America/New_York`, EST or EDT), the deck, how many people are aboard, food and water in days, hotel cash, days until the weekly tender, and power for the current minute. The sky and sun follow that same Florida day and night. P switches to a top-down plan of the current deck, where berths show a bed and heads show a toilet and a shower. Hover a room for its name, stocks, and who is inside.

## Layout

| Path | Role |
| --- | --- |
| `sim/` | Hull, rooms, crew, recipes, and the 60-second step. No Bevy. |
| `server/` | Load, catch up, save, and stream the world. |
| `ship-game/` | Bevy 0.18 viewer. |
| `docs/SIMULATION.md` | Rooms, goods, recipes, power priority, and the `Role` / `Command` seam. |
| `docs/bevy-plugins.md` | Bevy 0.18 plugins that fit the read-only WebGL2 viewer, and the ones that do not. |
| `client/public/` | Pages and the built WASM viewer. |

The repository is one Cargo workspace. `make test` and `make lint` cover `sim`, `server`, and `ship-game`. `make test` fails if the suite exceeds five minutes.

## Later

A participant will be another `Role` on the same `Command` enum. Stations already have recipe slots, and the viewer already has an unbound interaction action. Indirect control — schedules and conditions, rather than direct puppeting — can land on that seam. The current build does not do it.
