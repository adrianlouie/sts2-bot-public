# Bridge findings (step 1.1)

What the STS2MCP REST bridge gives us. Findings were made on game **v0.107.1** (2026-11-15, Steam
public branch, Apple Silicon) and the bridge was re-checked on **v0.111.1** (2026-11-16, see
"Re-target to v0.111.1" at the end). Fixtures are in `bot/tests/fixtures/v0.111.1/`, one raw JSON
per screen (the old ones stay in `v0.107.1/`).

## Setup that worked
- STS2MCP **v0.4.0**, built from source at commit `55e0648` ("Fix game API compatibility with
  STS2 v0.107") against our `sts2.dll`, `GodotSharp.dll` and `0Harmony.dll`: 0 warnings, 0 errors.
  Source was read first: it binds `localhost:15526` only, makes no outbound calls, and writes
  only a default `STS2_MCP.conf` (port) next to its DLL.
- Install: `mods/STS2_MCP.dll` plus `mod_manifest.json` copied as `mods/STS2_MCP.json`. The game
  logs `RUNNING MODDED! Loaded 1 mods` and `server started on http://localhost:15526/`.
- With a mod loaded the game uses a separate save tree, `modded/profileN/`, so the user's vanilla
  profiles are not touched. The bot uses **profile 2** (disposable).
- `GET /api/v1/profiles` lists the slots; its response contains the Steam account ID, so never
  record it as a fixture.
- The game's developer console is switched on with `"full_console": true` in `settings.save`
  (a backup is kept next to it). The backtick key opens it and `unlock all` unlocked everything
  on profile 2. `settings.save` is per Steam account, so this stays on until the line is removed.
- The roster is **5 characters**: Ironclad, Silent, Regent, Necrobinder, Defect. On the unlocked
  profile each reports `max_ascension` **10** (`GET /api/v1/profile`, `characters`).

## Screens recorded
Required, all present: `map`, `combat_monster`, `combat_elite`, `combat_boss`, `hand_select`,
`rewards`, `card_reward`, `event`, `rest_site`, `shop`, `treasure`, `game_over`.
Optional, present: `card_select` (an upgrade prompt), `bundle_select`.
Optional, **not** recorded: `relic_select`, `crystal_sphere`, `fake_merchant`, `overlay`.

`state_type` names the screen. Combat reports the room type (`monster`, `elite`, `boss`), the rest
site is `rest_site`, and the menu is `menu` with a `menu_screen` field.

**There was no boss-relic screen in Act 1.** Beating the Act 1 boss gave a choice of rare cards
(`card_reward`), and Act 2 opened with an Ancient event with 3 options (`event`). `relic_select`
stays in the API and in `OPTIONAL_SCREENS`; record it if it turns up.

## What is exposed
- Full player state, including hand, pile contents, relics, potions and energy.
- Per enemy: HP, block, status effects and **this turn's intents** (type, label, description).
- The full map as a graph, with the next options and a one-level lookahead.
- Shop items with prices, event options, rest options, treasure relics, reward items.
- Menu control: profile select, character select, continue and abandon run, tutorial popups.
- `GET /api/v1/profile` and `/compendium`: discovery and per-character stats for a profile.

## What is missing (matters for the simulator, plan Phase 4)
- **Draw pile order.** `draw_pile` is "sorted by rarity, matching in-game display" (STS2MCP
  `docs/raw-full.md`), so the real order is hidden. The fixtures agree: the pile is grouped, not
  shuffled. The sim has to sample draws, or our own mod must read the real order.
- **RNG state** and seeds for combat and map are not in the state.
- **Monster move history and AI state.** Only the current intent is shown, not past moves or the
  pattern counter, so the sim must reconstruct enemy patterns from the extracted game data.
- No standard-mode seed: `menu_select` with `seed` errors in standard singleplayer.

**Decision on our own mod:** not yet at step 1.1; taken at step 4.5a (see "Findings from step
4.5a"): the mod now exposes the draw order, the RNG streams and each enemy's move id.

## Actions seen working
`menu_select`, `play_card` (with `target` for single-enemy cards), `end_turn`, `claim_reward`,
`select_card_reward`, `proceed`, `choose_event_option`, `advance_dialogue`, `choose_rest_option`,
`choose_map_node`, `combat_select_card`, `combat_confirm_selection`, `select_card`,
`confirm_selection`, `cancel_selection`, `select_bundle`, `confirm_bundle_selection`,
`cancel_bundle_selection`, `claim_treasure_relic`, `proceed` from shop. Seen working live in the
step 1.5 audit: `use_potion`, `discard_potion`, `shop_purchase`, `skip_card_reward`. Still not
exercised live: `select_relic`, `skip_relic_selection`, `undo_end_turn` and the crystal-sphere
actions (see "Findings from step 1.5"). Responses are `{"status": "ok" | "error", ...}`.

## Quirks the step 1.2 client must handle
The first driver was a throwaway script; each of these broke it once.
- **Transitional states.** Right after an action the state can be incomplete, so the client must
  wait for a stable state and never act on a half-built one:
  - `unknown` while a run loads after `continue`
  - `monster` with no `battle` section as combat starts or ends
  - `map` with an empty `next_options`
  - `event` (Neow) with an empty `options` list
  - `rest_site` with an empty `options` list and `can_proceed: false` after choosing. With
    `can_proceed: true` it is settled (after a confirmed Smith, found live in 1.4): proceed
  - `treasure` with only a `message` ("Opening chest...") and no `relics`
- **`status: ok` does not mean it worked.** Claiming a potion reward with full potion slots
  returns `ok` and changes nothing. Re-read the state and compare.
- **Card selection can stick.** An upgrade `card_select` kept answering "Confirming selection from
  preview" without moving on, until `cancel_selection` and a different card were used. Cause
  unknown.
- **Menus:** `character_select` shows no `confirm`/`embark` for a moment after picking a
  character, and a `tutorial` popup (`advance`) can appear at the start of a run.
- A turn that is ending rejects `end_turn` ("Player actions are currently disabled").
- Runs are slow because of animations. The mod adds an **Instant Mode** checkbox to the game's
  settings screen; it was on for every run from step 1.3 on.

## How the step 1.2 client waits (`bot/bridge/client.py`)
`BridgeClient.act` POSTs one action, then polls until the state is *stable* (`is_stable`, the
transitional list above), *different* from before, *advanced* as the action requires, and read
twice in a row unchanged. Two things were found live and are covered by tests:
- Right after `choose_map_node` the game still reports the map, slightly changed, before the room
  loads. `choose_map_node` and `proceed` must therefore leave the screen (`state_type` changes).
- Right after `end_turn` the game still reports the old round, with the hand already changed.
  `end_turn` must reach a later round or another screen. The enemy turn then takes 4 to 9 s with
  animations, and `is_play_phase` is false while cards are drawn.
If the bridge says `ok` but nothing advanced by the timeout, `act` returns `changed=False`
instead of raising, so the agent can pick another action. A rejected action raises `BridgeError`.
Combat captured at the start of a fight can have `is_play_phase: false` (the elite and boss
fixtures do); that is a transitional state, not a settled one.

`character_select` has its stability rule now (step 1.3, below). `GET` map state also carries
`current_position`, which the fixture lacks; it is modelled as optional.

## Findings from step 1.3 (menus, selection screens, speed)
- **Menu options come in two shapes.** The main menu lists plain strings; game-mode and
  character-select list `{"name", "enabled"}` objects. `MenuState` flattens both (`options` =
  enabled names, `disabled_options` = the rest). Step 1.2's model rejected the live screen.
- **Embarking is a transition.** After `embark`, character select stays on screen with
  `confirm`, `embark` and `back` disabled, then the first event (Neow) appears with no options for
  a few seconds. `is_stable` treats character select without an enabled embark as unsettled, and
  `start_run` falls back to `wait_stable`'s full timeout instead of the short menu one.
- **`menu_select` for a character leaves the state unchanged** (the options look the same), so
  menu clicks use a 3 s timeout. Ascension cannot be chosen through the bridge; the profile's
  `preferred_ascension` (0) is used.
- **Selection screens wedge under random toggling.** `select_card` toggles, and `card_select` has
  no "selected" flag (`hand_select` does list `selected_cards`; the random agent does not use it). On an enchant screen (`NDeckEnchantSelectScreen`, Self-Help Book event) the
  game showed a preview with its own confirm and back buttons while the API said
  `preview_showing: false` and `can_cancel: false`. After extra toggles, `confirm_selection`
  answered `ok` and did nothing. Toggling the previewed card again and then confirming fixed it.
  Cause not proven; `RandomAgent` now does one pick, then confirm, then re-toggle plus confirm.
- **A selection action that does nothing used to cost 30 s** (the client timeout), so the runner
  now gives selection actions 5 s.

## Findings from step 1.5 (Phase 1 audit)
Game v0.107.1, Ironclad, A0, Instant Mode on. Batch: 10 live runs, seeds 200 to 209 (the first
one continued a run already in progress): 10 of 10 reached game over, 0 stuck, 0 errors, 568
steps, 781 s of wall time. Tool: `uv run python -m bot.tools.runstats runs/<game version>`.

**Screens reached:** monster, elite, map, event, rewards, card_reward, card_select, hand_select,
rest_site, shop, treasure. No boss, relic_select, crystal_sphere or fake_merchant (every run died
by floor 9).

**Bug found live and fixed:** a treasure room with nothing left to claim reports only
`treasure: {"can_proceed": true}` with no `relics`. `is_stable` waited for relics and the run died
with `BridgeTimeout` after 30 s (seed 101, floor 4). It is now settled when it can proceed, like
the rest site found in 1.4.

**Latency (where the ~1.2 s per action goes).** 762 of the 781 s were `act` time; the agent's own
`choose_s` is negligible. Median and p90 seconds of `act` by action:

| action | count | median | p90 |
|---|---|---|---|
| end_turn | 138 | 3.57 | 5.05 |
| choose_map_node | 35 | 2.68 | 2.85 |
| play_card | 278 | 0.50 | 0.67 |
| claim_reward, proceed, choose_event_option, shop_purchase, potions | 7 to 31 each | 0.22 to 0.25 | 0.23 to 0.28 |

- `end_turn` is 68% of all `act` time and `choose_map_node` 11%: enemy-turn animations and room
  loads, which are the game's time, not ours.
- One bridge GET takes about 34 ms warm (p90 about 55 ms). `localhost` and `127.0.0.1` are the
  same, so IPv6 resolution is not the cause. A cold first request after a pause costs 50 to 80 ms.
- Our fixed cost on a cheap action is about 0.22 s: the POST, then the poll loop's two reads with
  a 0.1 s sleep between them. Dropping `poll_interval` would save at most about 0.1 to 0.15 s per
  action, roughly 10% of a run, and a shorter gap makes it likelier to take a half-settled state
  as settled. **Left as is.** Speed is the game's animations, and Instant Mode is already on.

**Race, harmless:** after the `play_card` that kills the last enemy, the state can still look like
a play phase for a moment, so the next `end_turn` is rejected with "Not in combat" (seed 202). The
runner logs it as an invalid action and the next read is correct.

**Now handled, but not seen live** (shapes come from STS2MCP's docs and source, not recordings;
`bot/tests/test_bridge_minigames.py` says so): the `fake_merchant` screen (a relic-only shop that
takes `shop_purchase` and `proceed`) and the `crystal_sphere` minigame (`crystal_sphere_set_tool`,
`crystal_sphere_click_cell`, `crystal_sphere_proceed`). Both used to parse as `UnknownState` and
raise `StuckError`. The docs show a `cost` field on fake-merchant items, but the mod source and the
real shop send `price`; we follow the source. The generic `overlay` screen stays unknown: the mod
itself says it "may require manual interaction", so there is no safe action.

**Potion rewards with a full belt** are no longer offered (`legal._rewards`). The claim used to
answer `ok` and do nothing, which only burned the stuck budget.

**Enchant-screen wedge: found and fixed in step 3.4.** `NDeckEnchantSelectScreen` has its own
`%EnchantSinglePreviewContainer` and `%EnchantMultiPreviewContainer`; the mod only knew the upgrade
and generic preview containers, so `preview_showing` read false with the preview on screen and
`confirm_selection` clicked the screen's main Confirm, which only re-opens the preview (for
"up to 3" screens that Confirm stays enabled). The mod now keeps one list of every preview
container (`SelectionPreviewContainerNames`). **Seen live, fixed mod, 2026-11-17:** after three
`select_card` the game opens the multi-preview itself, `preview_showing` is true, and one
`confirm_selection` ("Confirming selection from preview") leaves the screen. Seen in step 3.2: the
heuristic agent bought **Kifuda** ("Enchant up to 3 cards") in an Act 2 shop and the screen could
not be confirmed for 50+ actions, across two runs. The agent no longer avoids enchanting relics and
event options; `SelectionDriver` also confirms at once when the preview is showing.
The shop's **relic index (9, Kifuda) and card-removal index (13) are verified**: both purchases
went through. Potion indexes are still unverified.

**A won run ends at 0 HP (seen live, step 3.2).** After the Act 3 boss (the Queen, floor 48) the game
shows the event `THE_ARCHITECT` and then kills the player: a feature still in development, so every
run, won or lost, reaches game over at 0 HP with the message "Run ended.". The old rule, "a living
player at game over is a win", was wrong. A run is won when it saw that event
(`bot.bridge.state.is_victory_event`, `bot.eval.stats.run_won`).

**Shop `proceed` refused (Act 3, seeds 516 and 518): Lord's Parasol, fixed in step 3.4.** It was not
the card removal. The player held **Lord's Parasol** (`LordsParasol.PurchaseEverything`), which on
entering a shop blocks the inventory's input (back button disabled), buys every stocked item for
free, then opens a non-cancelable card-removal screen. While the inventory is open the room's
proceed button is disabled, so every `proceed` was refused (26 in 2 s, then "stuck"); the items
turning unstocked one by one was the Parasol buying. The user's click on back worked once it ended.
The mod now reports `shop.busy` (the inventory's private `_isInputBlocked`, read by reflection) and
`shop.inventory_open`, `proceed` closes the inventory by its own `%BackButton` and says "Shop is
busy" if blocked, and the client treats a busy shop as not stable, so it waits. **Seen live, fixed
mod:** after a Parasol shop (`inventory_open` true, `proceed` true, everything unstocked), `proceed`
went to the map at the first try. **Not seen live: `busy: true`.** The Parasol finished within one
0.3 s poll (Instant Mode), so that state is covered by unit tests only. A Parasol can also buy a
Kifuda, which opens an enchant screen mid-shop (seen live).

**Not verified live, and why:** `select_relic`, `skip_relic_selection` (no run reached a boss),
`undo_end_turn` (nothing calls it), the crystal sphere and fake merchant (Act 2 events; no run got
there). A smarter agent in Phase 3 will reach them.

## Open items
- Does the Act 1 boss ever offer a relic choice (`relic_select`) on other characters or acts?
- Character-specific fields (the Regent's stars, the Defect's orbs) are not in these Ironclad
  fixtures. Step 1.2's models must treat them as optional.
- Is the `max_ascension` of 10 the real game cap or just what `unlock all` sets?

## Re-target to v0.111.1 (2026-11-16)
- **Upstream STS2MCP 0.4.0 stopped loading.** The game log said `Loaded 0 mods (1 total)` with
  `TypeLoadException: ... Entities.Multiplayer.LobbyPlayer`: v0.111.1 removed that type. Only the
  lobby code was affected. We forked the mod into `mod/` (`mod/README.md`): `ConnectedPlayerIds`
  became `PlayerIds`, and `StartRunLobby.MaxPlayers` became the private `_maxPlayers`. The REST
  API is unchanged and `bot/bridge/` needed one change.
- **Typed model:** event options carry optional `relic_name` and `relic_description` (Ancient
  relic options). The mod already sent them; the old fixture was a non-ancient event.
- **Fixtures** were harvested from live run logs (`bot/tools/harvest_fixtures.py`). `combat_elite`
  and `combat_boss` were **copied from v0.107.1**, not re-recorded (the user judged the state
  unchanged apart from animation); see `fixtures/v0.111.1/CARRIED_OVER.md`. `combat_elite` was
  re-recorded in the step 2.5 audit; `combat_boss` still is the carried-over one.
- **Live check:** 3 + 8 random-agent runs (seeds 0..2 and 300..307) played to game over with no
  stuck state or invalid action. `/api/v1/compendium` now also has `potion_lab` (66 ids), a way to
  check potions in step 2.3b.

## Audit 2.5 (Phase 2 audit, the Phase 1 code)
Read the bridge client, models, legal actions, menus, runner, run log and tools against what the
mod really emits (`mod/McpMod.StateBuilder.cs`, `McpMod.Actions.cs`, `McpMod.Helpers.cs`), because
the recorded fixtures only hold the happy path. Every item has a test in
`bot/tests/test_bridge_robustness.py` or `test_tools_robustness.py` that names the mod code it
imitates. Fixed:
- **A failed read crashed the run.** HTTP 500 (the mod's reply when building a state throws) and 409
  (multiplayer), timeouts and cut-off reads are now `TransientBridgeError` and are polled through
  until the deadline; a refused connection is `BridgeUnavailable`. Both are `ConnectionError`s, so
  the live tests that skip when no game answers still do.
- **Screens that are still loading counted as settled.** A shop or Fake Merchant with an `error`
  (inventory not ready; `can_proceed` was true, so the bot left the shop at once), a hand select
  whose `battle` is only an `error`, a main menu with no options and a reply with no `state_type`
  are all unsettled now.
- **Models rejected what the mod sends.** Text read with `SafeGetText` can be null, `prompt` and a
  boss's `id`/`name` can be missing, `battle` can be only an `error`, a still-loading treasure is
  only a `message`. Fields the models did not declare (reward potion fields, `selected_cards`,
  `preview_cards`, crystal cell flags, menu `characters`/`lobby`/`body`, `overlay`, `room_type`)
  are declared now, so the "no unmodelled fields" test can see them.
- **Legal actions the mod rejects or never offered.** No bundle pick while a preview is open; a
  full belt with a potion reward on offer can discard a potion (a full belt used to skip every
  potion reward for the rest of the run). The crystal-sphere tool flags now mean visible *and*
  enabled: that is a change in the mod fork, so it only takes effect once the new DLL is installed.
- **The runner.** A settled screen with no legal action is re-read for 5 s before it is "stuck"; a
  popup that opens mid-run (the generic `tutorial` popup) is dismissed (`dismiss_popup`); any
  other menu screen during a run is a `StuckError`, never clicked.
- **Menus.** `start_run` knows the `tutorial` screen and survives a rejected `menu_select`
  (three in a row raise `MenuError`).
- **Run log.** `load_run` raises `ValueError` naming the line for a step missing a field or a line
  from another game version; a log is never overwritten (`-2`, `-3` before the extension); a
  `run_end` after an error has the same keys as a normal one. `RunResult.won` is new: the mod's
  game-over message is always "Run ended.". A loss is a dead player (every recorded loss had 0
  HP); a living player is *assumed* to be a win, and no win has been seen yet.
- **Tools.** `harvest_fixtures` checks `--version` against the logs and keeps existing fixtures
  unless `--force`; `record_fixture` and `record_compendium` report a missing `release_info.json`
  and an HTTP status; `runstats` prints the agent time, counts the game-over screen, warns on mixed
  game versions and skips a malformed log.

Not fixed, with the reason:
- The 10 s per-read timeout is not capped by `act`'s deadline, so a menu click that hangs can wait
  longer than `MENU_TIMEOUT`. A cap needs a timeout argument on the `Transport` protocol.
- The state cannot say whether a potion works outside combat (`can_use_in_combat` merges CombatOnly
  and AnyTime, and `PassesCustomUsabilityCheck` is hidden), so some `use_potion` actions will be
  refused. Plan 3.1 can add a `usage` field to the mod if it matters.
- Suspected, not proven (each needs the live game or the decompiled source): a hand select's
  `ActiveHolders` shrinking as cards are picked, `Proceed` in the Fake Merchant, cards that target
  an ally, a slow enemy turn over 30 s ending the run, and `RandomAgent` keeping a stale `_picked`
  between two "Choose a card." screens.
- Checked live, only partly: **shop indexes** (7 card purchases over 12 runs: the gold paid equals
  the listed price and exactly the listed index became unstocked, so card indexes line up with the
  mod's purchase order). A relic or potion was never affordable to the random agent, so those two
  indexes (the state lists cards, then relics, then potions, then removal) are **still unverified**;
  3.1 should check them the first time it buys one. **Rest-site indexes** (two choices: `HEAL`
  raised HP 51 to 75, `SMITH` opened the card select; `HEAL` and `SMITH` were the only options
  listed) line up for those two ids; other options (such as a relic's) were not seen.

Live check (2026-11-17, game v0.111.1, bot profile 2, Instant Mode on, Ironclad, A0, seeds 400 to
409, `bot.agents.random_agent --runs 10 --seed 400 --log-dir runs`): **10 of 10 reached game over,
0 invalid actions, 0 stuck, 0 ended in an error**, 690 steps, floors 2 to 11 (every run died in Act
1, so `RunResult.won` was false for all 10 and no win has been seen). The runs reached elites,
shops, rests, the treasure room, card and enchant selects, potion use and discards. Two things the
fixtures lacked came out of the logs: a **play-phase elite fight** (the new `combat_elite`) and a
**potion reward** (`fixtures/v0.111.1/extra/rewards_potion.json`, its fields now typed). The elite
showed an attack label `1x3` (three hits of 1): the extracted Phantasmal Gardener data was right
and the live-agreement test only knew single hits, so it now accepts `DxN` labels. `select_card`
had 4 no-op actions of 16 (the known selection-screen behaviour, p90 5 s from the selection
timeout).

## Findings from step 3.1 (combat heuristic, live)
Live check (2026-11-17, game v0.111.1, bot profile 2, Ironclad, A0, agent seeds 500 to 519,
`bot.agents.compare --runs 20 --seed 500 --log-dir runs/cmp-3-1c`): 40 runs, 0 failed. Numbers and
verdict are in `docs/PLAN.md` (3.1).

- **Attack labels are the damage the player will take, before block.** `McpMod.StateBuilder`
  calls `IntentModel.GetIntentLabel`; `AttackIntent.GetSingleDamage` runs `Hook.ModifyDamage` with
  the enemy as dealer and the player as target. So a label already includes the enemy's Strength
  and Weak and the player's Vulnerable: do not apply them again. `"3x4"` is four hits of 3.
- **Thorns is blockable.** `ThornsPower.BeforeDamageReceived` damages the attacker with
  `ValueProp.Unpowered | SkipHurtAnim` (not `Unblockable`), once per powered-attack hit, even if
  the hit only broke block. Block played before the attack absorbs it.
- **Skittish blocks after the whole card.** `SkittishPower.AfterAttack`: once per turn, after a
  card attack that dealt unblocked damage, the enemy gains its amount as block. Whether it has
  fired this turn is internal data and not in the state.
- **The state can lag the game by a moment (stale state).** 7 of about 3,600 heuristic actions
  were refused with "Target ... not found among alive enemies", "card_index ... out of range",
  "Not in combat" or "Rest site room is not open", and the run went on after each. The action
  before had succeeded, but the next state called stable still showed the old situation: an enemy
  killed by the previous card still listed (seeds 509, 510, 511), a played card still in the hand
  (504), a won fight still "in combat" (500, 514, once with no living enemies at all), a rest site
  not yet open (512). Likely cause, **not verified**: `wait_stable` can return a read taken before
  the game finished applying the action. The report counts these apart from agent misuse
  (`bot.agents.compare`, `_STALE_STATE_ERRORS`). Still open.
- **A game hang: the Punch Off event.** During a random run (seed 506, before the final
  comparison) the game froze on entering the `PunchOff` event: `NHitSparkVfx.Create` logged
  `Parameter "particles" is null` in a loop (about 14 MB/s into `godot.log`, 550 MB in a minute)
  and the bridge stopped answering. Cause not investigated; it may be Instant Mode skipping the
  particle setup. Recovery: quit the game, relaunch, `abandon_run` (the main menu offers
  `continue`, which would re-enter the event). `bot.agents.compare` records a timeout as a failed
  run and stops after three in a row.
- **`start_run` resumes a saved run.** After stopping a run early the game is mid-run and the next
  `start_run` continues it, so a half-played run is counted as a new one. Finish or abandon it
  first.

## Findings from step 4.5a (combat snapshot and debug state)
The differential test (plan 4.5) replays recorded fights in the sim, which needs what the stock
bridge hides: the draw order, the RNG state and the monsters' move ids. The mod now exposes them;
the existing fields are unchanged, so older clients and fixtures still parse. Source:
`mod/McpMod.CombatSnapshot.cs` and the `debug` blocks in `mod/McpMod.StateBuilder.cs`.

- **`GET /api/v1/combat_snapshot`** returns what a Harmony prefix on `CombatManager.SetUpCombat`
  captured, *before* `PopulateCombatState` shuffles the deck: `combat_seq` (counts fights from 1 per
  game launch), `game_version`, `run_seed`, `ascension`, `encounter_id`, `room_type`, `rngs`, `player`
  (HP, gold, potion slots, potions), `deck` (in deck order, with enchantments), `relics` (with
  counters) and `monsters` (`id`, `combat_id`, `slot_name`, rolled `hp`, and the public bool and int
  properties of the model, e.g. `IsFront`, `IsAlone`). HTTP 404 with `{"error": "No combat has started
  yet"}` before the first fight; an older mod answers `Not found`.
- **`rngs`** is every run stream the game serializes (`RunRngSet.ToSerializable`), by snake_case name:
  `counter` and `state`, the four xoshiro words as decimal strings (a JSON number cannot hold a
  `u64`). The sim resumes a stream from it (`Rng::from_game_state`). Streams include `shuffle`,
  `monster_ai`, `niche`, `combat_card_generation`, `combat_card_selection`, `combat_targets`,
  `combat_energy_costs`, `combat_potion_generation`, `combat_orbs`, `up_front`, `unknown_map_point` and
  `treasure_room_relics`.
- **`debug` on the player** (in combat only): `combat_seq`, `draw_order` (the true `DrawPile.Cards`
  order, top first; `draw_pile` stays sorted by rarity), `hand`, `discard`, `exhaust` (each as `id` and
  `upgrade`) and `powers` (every power with its amount, hidden ones included).
- **`debug` on each enemy:** `slot_name`, `monster_id`, `move_id` (`NextMove.StateId`) and `powers`.
- **A lone monster has `slot_name: null`.** The replay therefore keys enemies by `combat_id`, which is
  unique and stable for the fight, never by list position (the bridge drops dead enemies).
- **A monster's first move is not in the snapshot:** moves are rolled after `SetUpCombat`, so the
  first `debug.move_id` comes from the first state of the fight.
- **Do not swap the DLL under a running game.** The old assembly stays loaded and the bridge answers
  `Internal error: Bad IL range` until the game restarts.
- **Run logs are schema 2:** the runner writes a `combat_start` line with the snapshot before the first
  step of each fight (`bot/runlog.py`); `bot.tools.record_fights` turns logs into fixtures under
  `sim/tests/fixtures/<version>/fights/`.

## Findings from step 4.5c (`actions_running`)
- **The bridge used to answer an action before the game had finished it.** `POST` answered `ok` and
  the next state could still lack a played card's effects: Battle Trance's draw, Fight Me's Strength,
  a potion's power or Energy, Bash's Vulnerable. 4.5b measured it as 16 of 20 first divergences.
- **Every state now has `actions_running`** (`WithActionsRunning` in `mod/McpMod.Helpers.cs`, applied
  in both `HandleGetState` routes): `RunManager.ActionExecutor.IsRunning`, true from the moment an
  action is enqueued until the queue has nothing ready. An action paused for a player choice
  (Discovery, a hand select) leaves the executor idle, so a choice screen reports `false`.
- **`is_stable` is false while it is true** (`bot/bridge/client.py`), so `act` and `wait_stable` wait
  for it. A mod that does not send the field counts as idle, so older mods still work for play; the
  recorder (`bot.tools.record_fights record`) refuses one, and `export` skips logs without it.
- **Old DLLs** are kept beside the installed one as `STS2_MCP.dll.4.5a-original`.

## Findings from step 4.5c2 (a click the game ignored)
- **A `select_card` on a potion's choice screen can do nothing.** After a Skill Potion or Power Potion
  (and in two of 41 recorded fights) the first click got `ok` but the screen stayed: the client returns
  `changed: false` and the next state shows the same cards. The agent clicks again and the second click
  chooses. The recorder logs both clicks, and the replay (`replay::stuck_click`) does not apply the
  first. The cause in the mod or the game is not found; a bot that clicks again after `changed: false`
  on a card screen already copes.
- **`changed: false` is not always a no-op.** `_advanced` (`bot/bridge/client.py`) wants a higher round
  number, so an `end_turn` that changes the turn within one round also logs `false` (f27, step 15).
- **Selection screens.** A `card_select` for several cards (Neow's Fury: "Choose up to 2 cards") takes
  `select_card` per card and then `confirm_selection`. A one-pick `hand_select` (Burning Pact) lists only the
  unmarked cards, re-indexed, with the marked one in `selected_cards`; a second mark swaps the first and a
  click on an index no longer listed does nothing. All of these can log `changed: false` for a click that
  did act, so the replay reads the screen, not the flag, except for the one-pick `select_card` described
  above.
