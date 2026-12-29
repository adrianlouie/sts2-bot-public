# Plan

Each step is sized to one PR. Write the acceptance test before the code. Check a box only when the
PR is merged.

## Decisions
- [x] Goal: win at the highest Ascension with **every character**, playing the **real game** on
  this Mac (decided 2026-11-15).
- [x] No external or LLM APIs anywhere. Local models only (decided 2026-11-15).
- [x] Stack: **Rust** simulator and search, **Python** (uv, PyTorch on MPS) for the bridge
  client, ML and evals, **C#** only inside the game (decided 2026-11-15).
- [x] Order: play the real game first (bridge + baseline bot), then build the simulator and
  learning (decided 2026-11-15).
- [x] Bridge: start with the STS2MCP mod's REST API (MIT). Write our own mod only for what it
  lacks (decided 2026-11-15, revisited in 1.1).
- [x] Patch strategy: data-driven sim, feature-based card inputs, version-tagged everything, and
  fine-tune rather than retrain (see `CLAUDE.md`, "Patch resilience", and Phase 7).
- [x] Repo: private [sts2-bot](https://github.com/adrianlouie/sts2-bot), local at `~/sts2-bot`. No Claude attribution on
  commits or PRs.
- [x] Target the Steam **public branch**, not the beta (decided 2026-11-15; the game was v0.107.1 then, v0.111.1 since 2026-11-16).
- [x] Highest Ascension and roster, confirmed in game on the unlocked bot profile (step 1.1,
  2026-11-15): five characters (Ironclad, Silent, Regent, Necrobinder, Defect), max Ascension 10
  each. Whether 10 is the true cap or just what `unlock all` sets is still to check.
- [x] First character: **Ironclad**, through Phase 5 (live search beating the baseline). The other
  four get simulator support in 4.7, in the order Silent, Defect, Regent, Necrobinder (decided
  2026-11-15). Bridge models cover all five from the start.

## Phase 0: Repo setup
- [x] 0.1 CLAUDE.md, docs (PLAN, SETUP, CREDITS, GLOSSARY),
  PR template, `.gitignore` (initial commit on `main`, 2026-11-15)
- [x] 0.2 Toolchain scaffold: install Rust; Cargo crate `sim/` (lib, one passing test); uv
  project with `bot/` package, ruff, pytest; CI on GitHub Actions running both (the C# mod is not
  built in CI because it needs the game's DLLs) — test: CI green on an empty-but-real scaffold
- [x] 0.3 Private GitHub repo [sts2-bot](https://github.com/adrianlouie/sts2-bot), `main` pushed
  (2026-11-15). Requiring CI before merge waits for 0.2, which adds CI

## Phase 1: Bridge to the real game
- [x] 1.1 Install STS2MCP on v0.107.1 and check every screen type (combat, hand select, rewards,
  card reward, map, event, rest, shop, treasure, boss relic, game over). Record one raw JSON
  fixture of each under `bot/tests/fixtures/<version>/`. List what is missing (draw pile order,
  RNG, monster move history, a speed-up option) and decide whether we need our own mod.
  Confirm the max Ascension and roster — test: fixture for every screen type. Done: findings in
  `docs/BRIDGE.md`. 12 screens plus `card_select` and `bundle_select` recorded; the Act 1 boss gave a
  rare-card choice, not a boss-relic screen, so `relic_select` is optional and unrecorded. Draw
  order, RNG and enemy move history are not exposed; our own mod is deferred to step 4.5
- [x] 1.2 `bot/bridge/` typed state models (pydantic) and an action client that waits for a stable
  state after each action — test: every fixture parses; round-trip of every action's JSON. Done:
  `state.py`, `actions.py`, `client.py`; findings in `docs/BRIDGE.md`
- [x] 1.3 Random legal-action agent (Ironclad) plays whole runs — test: 10 live runs reach game over with no
  stuck state or invalid action. Done: 10 of 10 runs reached game over, 0 invalid actions, 0 stuck
  (12m58s, game v0.107.1, Ironclad, A0, seeds 0 to 9; one run was a continued one). Code:
  `bot/bridge/{legal,menu}.py`, `bot/agents/{random_agent,runner}.py`; findings in
  `docs/BRIDGE.md`. The live test is opt-in: `STS2_LIVE_RUNS=10 uv run pytest -m live
  bot/tests/test_random_agent_live.py`. The runs did not record how far each got, so 1.4's logger
  must, and the 1.5 audit checks which screens and actions the runs actually reached
- [x] 1.4 Run logger: each state, legal action set, chosen action and game version to JSONL under
  `runs/` (git-ignored) — test: a logged run reloads into the same typed states. Done:
  `bot/runlog.py` (`RunLogger`, `load_run`), hooked into `play_run` and `run_many`; the raw bridge
  JSON is logged, with per-step agent and bridge timings. The live test also checks each run's log
  reloads and ends at game over. Found live and fixed: a rest site with no options but
  `can_proceed` (after a confirmed Smith) is settled, not transitional
- [x] 1.5 Phase 1 audit. Also: profile the ~1.2 s per action seen in 1.3 (bridge latency versus
  `act`'s settle polling) and tighten it if it is ours; verify live the actions 1.3 may not have
  reached (`use_potion`, `discard_potion`, `shop_purchase`, `skip_card_reward`, relic and
  crystal-sphere); find the cause of the enchant-screen wedge (confirm did nothing). Done: all
  checks clean; 10 live runs (seeds 200 to 209) all reached game over. Latency is the game's
  (`end_turn` is 68% of `act` time; one GET is 34 ms), so the poll interval is unchanged. Verified
  live: `use_potion`, `discard_potion`, `shop_purchase`, `skip_card_reward`. Not reached, so
  unverified: `select_relic`, `skip_relic_selection`, crystal sphere, fake merchant (the last two
  now have models and legal actions from the mod's docs). Wedge: candidate cause from the mod
  source, not reproduced. Bugs fixed: treasure room with only `can_proceed` timed a run out; full
  belt offered a potion claim that does nothing. New tool `bot/tools/runstats.py`. Details in
  `docs/BRIDGE.md`

## Phase 2: Game data extraction
- [x] 2.1 Decompile `sts2.dll` with ilspycmd into `decompiled/<version>/` and map where cards,
  relics, potions, powers, monsters, encounters and events are defined — a findings note,
  no code yet
- [x] 2.2 Extractor for cards and relics → `data/<version>/cards.json`, `relics.json`, with a
  JSON schema — test: counts match the in-game compendium (bridge `/api/v1/compendium`). Done as
  set equality of ids: 578 cards, 297 relics. By reflection, not source parsing.
- [x] 2.3a Extractor for monsters (moves, intents, HP ranges, AI patterns), encounters and acts →
  `data/<version>/monsters.json`, `encounters.json`, `acts.json` — test: schema validates; spot
  checks against fixtures. Done: 119 monsters (102 in an act pool), 87 encounters (80), 4 acts.
  Move graphs are read by reflection, with Ascension 0..10 collapsed into variants; branch
  conditions are IL hints, not rules. Cross-checked against the three recorded
  live fights (HP and intent damage agree).
- [x] 2.3r Re-target to game v0.111.1 (unplanned: Steam auto-updated on 2026-11-16 and broke the
  bridge mod). Fork STS2MCP into `mod/` and fix it; re-extract cards, relics, monsters, encounters
  and acts into `data/v0.111.1/`; harvest fixtures from live runs; move every version pin; keep a
  game copy — test: the whole suite passes on v0.111.1 and the extracted ids equal the live
  compendium (596 cards, 299 relics). Done: details in `docs/BRIDGE.md`. `combat_elite` and `combat_boss` fixtures are carried over from
  v0.107.1. Auto-update is still on in Steam (user to turn off)
- [x] 2.3b Extractor for potions and powers → `data/<version>/potions.json`, `powers.json` — test:
  schema validates; spot checks against fixtures. Done: 65 potions, 265 powers on v0.111.1, with
  the potion ids equal to the live compendium's `potion_lab` (66 ids, the one extra is the mock
  potion). Counts were checked against the decompiled source, not only the extractor. Split from the original 2.3b, which also listed
  events.
- [x] 2.3c Extractor for events, each act's events and ancients (`ActModel.AllEvents`,
  `AllAncients`, the shared events) → `data/<version>/events.json` — test: schema validates; spot
  checks against fixtures. Done: 68 events (59 plus 9 ancients) and the pools of each act, on
  v0.111.1. Events are described, never run: pages and options come from the rules text, and the
  class's IL gives each option's handler, what handlers touch (`*Cmd` calls and model ids), an
  ancient's relic offers, and an `IsAllowed` hint.
  Every discovered event on the bot profile is in the data. Phase 2 extraction is now complete.
- [x] 2.4 Version diff tool: `numbers changed`, `new`, `removed`, `new mechanic` — test: a
  hand-made pair of data sets produces the expected report. Done: `uv run python -m bot.extract
  diff <old> <new>` (`--format text|json`, `--out`) in `bot/extract/diff.py`. It diffs semantic
  views, not raw JSON, in five categories (numbers, properties, hooks, text, code hints). On the
  real v0.107.1 to v0.111.1 pair it found 9 monsters with changed numbers that the id-level notes
  had missed
- [x] 2.5 Phase 2 audit. Done in two PRs. Part 1 (#15, Phase 1 code): transient bridge errors
  retried, unloaded shops no longer count as settled, models accept the nulls the mod sends,
  legal actions match the mod, the runner waits for empty screens and dismisses popups, run logs
  validate and never overwrite, tools protect fixtures; live check 10 of 10 runs to game over with
  0 invalid actions, shop card indexes and rest-site indexes verified. Part 2 (`audit/phase-2`):
  ModelDump 5 keeps float consts (data re-extracted), errors name the item, CLI errors are
  messages, schemas stricter, samples re-cut to v0.111.1. Findings and open items in
  `docs/BRIDGE.md`. **Phase 2 is complete.**

## Phase 3: Heuristic baseline bot (live)
- [x] 3.1 Combat heuristics: greedy one-turn plan from the live state (block what is needed, then
  damage, with simple power and potion rules) — test: beats the random agent on fixed seeds.
  Done: `bot/agents/heuristic.py` plays combat, `bot/agents/compare.py` compares it with the random
  agent. Live, Ironclad A0, v0.111.1, agent seeds 500 to 519 (`runs/cmp-3-1c`, 20 runs each):
  combat win rate **163/182 = 89.6% [84.3%, 93.2%]** against random **49/69 = 71.0% [59.4%,
  80.4%]** (intervals do not overlap); mean floor 13.4 against 5.5; no run won. Run-level
  bootstrap: +18.6 points [12.7, 25.5].
- [x] 3.2 Out-of-combat heuristics: card tier and synergy scores, map path scoring (elites vs
  HP), shop, rest, events — test: unit tests on recorded choice fixtures
  Done: `bot/agents/choices.py` (one rule per screen), `card_value.py`, `deck.py`, `event_text.py`,
  `selection.py`; 22 recorded choice fixtures in `bot/tests/fixtures/v0.111.1/choices/`. Live,
  Ironclad A0, v0.111.1, agent seeds 500 to 516 (`runs/cmp-3-2`, 17 runs, measured at `e9a39eb`)
  against the 3.1 agent on the same seeds (`runs/cmp-3-1c`): mean floor **23.2 against 14.1,
  +9.1 floors, run-level bootstrap [+3.9, +14.6]**; combat win rate **208/224 = 92.9% [88.7%,
  95.6%]** against 149/165 = 90.3% [84.8%, 93.9%] (Wilson intervals overlap, so no combat claim;
  3.2 changed no combat code); **1 run won** (seed 516: beat the Act 3 boss, the Queen, at floor 48; the
  3.1 agent won none).
- [x] 3.3 Eval harness: folded into 3.2 (decided 2026-11-17). `bot/agents/compare.py` takes any two
  agents (`--baseline`, `--candidate`, `--baseline-log-dir`) and reports run-level bootstrap
  intervals (`bot/eval/stats.py`). Not done, moved to 3.4: results written to a version-tagged
  `results/` folder, and other characters (need 4.7).
- [x] 3.4 Phase 3 audit. Also write version-tagged `results/` (left from 3.3). Ironclad baseline at A0 recorded here; the other characters
  are added as 4.7 gives them simulator support
  Done: both live wedges found and fixed in the mod (Lord's Parasol shop, Kifuda enchant preview),
  `results/v0.111.1/` written, edge cases and fixtures audited.
  Ironclad A0 baseline (`results/v0.111.1/IRONCLAD-heuristic-vs-heuristic-3.2-seed500-516.json`,
  measured at `e9a39eb`): 3.2 agent 208/224 fights = 92.9% [88.7%, 95.6%], mean floor 23.2, 1 of
  17 runs won; 3.1 agent 149/165 = 90.3% [84.8%, 93.9%], mean floor 14.1, 0 won. Other
  characters wait for 4.7.

## Phase 4: Rust simulator (combat)
- [x] 4.1 Core combat state: piles, energy, draw/discard/exhaust, turn loop, seeded RNG — test:
  hand-written turn scripts
  Done: `sim/src/{rng,card,pile,combat}.rs`. The RNG is the game's own (Xoshiro256**, xxHash64
  seeds, `StableShuffle`), tested bit for bit against vectors from the game's DLL
  (`tools/RngVectors`, `sim/tests/rng_matches_game.rs`). 18 turn scripts in
  `sim/tests/turn_scripts.rs`, with draw orders worked out independently.
  Effects, powers and monsters are still stubs
- [x] 4.2a Data-driven card effects from `data/<version>/cards.json` through a small effect DSL;
  unknown effects are reported, not guessed — test: every card of one character either simulates
  or is listed as unimplemented
  Done: `sim/src/{effect,creature}.rs`, `sim/effects/ironclad.toml`, `sim/tests/card_effects_ironclad.rs`.
  The DSL reads each op's numbers from the card's extracted vars. 51 of the 90 Ironclad cards play
  (damage, block, draw, energy, HP, power stacks, random targets); the other 39 are pinned in the
  test as unimplemented, each with its reason in the TOML. A card that overrides a game hook beyond
  `OnPlay` cannot be given a program until the entry acknowledges the hook. The step was split
  because it passed 1,500 lines.
- [x] 4.2b 20 of the 39 Ironclad cards 4.2a left, the ones that read game state: calculated amounts,
  conditions, the combat history, hand operations and per-card state (Rampage) — test: the same
  acceptance test with the pinned list shrunk to 19 cards, and a behaviour test per card
  Done: `Quantity`, `Cond`, `Amount::{Calculated,Read,If}` and eight new ops in `sim/src/effect.rs`;
  a combat history and per-card vars in `sim/src/combat.rs`; `sim/tests/card_effects_ironclad_4_2b.rs`.
  Split from the original 4.2b because choices and card generation change the shape of the combat
  API
- [x] 4.2c The 7 Ironclad cards that need player choices or auto-play: Armaments, Brand, Burning
  Pact, Headbutt, True Grit (`Combat::choose`), Cascade and Havoc (auto-play) — test: the same
  acceptance test with the pinned list shrunk to 12 cards, and a behaviour test per card
  Done: a frame stack in `sim/src/combat.rs` (`PlayOutcome::NeedsChoice`, `Combat::choose`,
  `unmodelled`), five new ops and `Amount::Sum` in `sim/src/effect.rs`, and
  `sim/tests/card_effects_ironclad_4_2c.rs` (24 tests). Split from the original 4.2c because card
  generation needs the extraction to record the pool order
- [x] 4.2d The 5 Ironclad cards that generate or transform cards: Anger, Outrage, Infernal Blade,
  Stoke (generation) and Primal Force (transform). Needs a `pool_index` in `ModelDump` and
  `cards.json`, the generation stream, a free-this-turn cost kept in a side table by uid, and
  `CombatSetup` locked cards — test: the same acceptance test with the pinned list shrunk to the
  seven cards that need powers or hooks (4.3): Crimson Mantle, Drum of Battle, Howl from Beyond,
  Inferno, Midnight, Stomp, Thrash
- [x] 4.3a Power hooks and the five core modifiers: `PowerDb`, value props, Strength, Dexterity,
  Vulnerable, Weak and Frail, duration tick-down, card cost modifiers, and the 7 Ironclad cards
  4.2d left pinned (Crimson Mantle, Drum of Battle, Howl from Beyond, Inferno, Midnight, Stomp,
  Thrash) — test: the pinned list in `sim/tests/card_effects_ironclad.rs` is empty, plus a
  behaviour test per power and per card
  Done: `sim/src/power.rs` (`PowerDb`, `PowerInstance`), `sim/src/combat/hooks.rs` (value props, the
  damage and block pipelines, turn-start and enemy-turn-end hooks), `sim/src/combat/card_hooks.rs`
  (cost modifiers, `AfterCardExhausted`, `BeforeCardPlayed`, `AfterCardEnteredCombat`,
  `AfterAutoPostPlayPhaseEntered`), two new ops and `sim/tests/{powers,card_effects_ironclad}_4_3a.rs`.
  All 90 Ironclad cards now play
- [x] 4.3b Behaviour for the other powers that Ironclad cards apply (Barricade, Corruption, Demon
  Form, Feel No Pain, Rage, Juggernaut, ...) — test: a pinned list of stack-only powers shrinks
  to empty for every power `ironclad.toml` references (`sim/tests/powers_coverage.rs`). Split by
  the machinery each group needs:
  - [x] 4.3b1 Turn boundaries and passive modifiers: Barricade, Demon Form, Plating, Pyre,
    Aggression, No Draw, Setup Strike, Mangle, Flame Barrier, Colossus, Tank, Cruelty, Unmovable
    Done: `hook_coverage` in `sim/src/power.rs` and `sim/tests/powers_coverage.rs` (12 powers left
    pinned), `Combat::enemy_attack`, `max_energy`, the turn-boundary hooks in `hooks.rs`
  - [x] 4.3b2 Card-event powers: Corruption, Free Attack, Feel No Pain, Dark Embrace, Juggernaut,
    Rage, Rupture, Vicious, Juggling
  - [x] 4.3b3 Auto-play and play count: Hellraiser, Stampede, One Two Punch
    Done: `STACK_ONLY` is empty; the play count (`card_play_count`, the replay loop in
    `Combat::resume_until`), Hellraiser's draw hook, a resumable end of turn (`Frame::TurnEnd`,
    `end_turn` returns a `PlayOutcome`) and `sim/tests/powers_4_3b3.rs`
- [x] 4.3c Status and curse cards in combat (Wound, Burn, Dazed, Slimed, the curses)
  Done: turn-end cards in hand (`Combat::do_turn_end`), Void, `Hook.ShouldPlay` for Normality and
  Enthralled (`PlayError::BlockedByHook`), Blur, `EffectDb::load_all` and
  `sim/effects/status_curse.toml`; `sim/tests/status_curse_coverage.rs` and
  `status_curse_cards.rs`
- [x] 4.3d Relics and potions in combat, split in four PRs that share one acceptance test,
  `sim/tests/relic_coverage.rs` (every relic with an in-combat hook is modelled or pinned in
  `PENDING` with its step; each PR shrinks `PENDING`):
  - [x] 4.3d1 Relic machinery, the Ironclad and Common relics, Ice Cream, Bread, Paper Phrog and
    Paper Krane
    Done: 29 relics left `PENDING` (200 to 171): 26 modelled and 3 that act outside combat (Book of
    Five Rings, Meal Ticket, Regal Pillow). `sim/src/relic.rs` (`RelicDb`, `RelicInstance`,
    `relic_hook_coverage`), `sim/src/combat/relic_hooks.rs`, `Combat::with_relics`, `settle`,
    `heal_player`, `start_turn` reordered to `SetupPlayerTurn`; `sim/tests/relic_coverage.rs` (the
    acceptance test, 5 tests) and `relics_4_3d1.rs` (44). Paper Krane is a Silent relic, modelled early because an old TODO named it.
  - [x] 4.3d2 Uncommon, Rare and Shop shared relics (59 in `PENDING`), split by hook family; Belt
    Buckle, Reptile Trinket and Petrified Toad need potions and moved to 4.3d4
    - [x] 4.3d2a Turn start, energy, draw and room relics (19)
      Done: all 19 left `PENDING` (171 to 152): 16 modelled and Eternal Feather, Planisphere and
      Lucky Fysh as run-only. `RoomKind` and `Combat::with_room`; a pausable turn start
      (`Frame::TurnStart`, `Combat::begin_turn`); `ChoiceKind::DiscardAndDrawFromHand` (any number of
      picks) and `ChooseGeneratedCard` (`Combat::offered_cards`); the Vigor power; relic hooks
      `AfterBlockCleared`, `BeforeSideTurnEnd` and `ShouldFlush`. Tests: `nothing_is_pending_for_step_4_3d2a`
      in `relic_coverage.rs` (the acceptance test) and `relics_4_3d2a.rs` (34).
    - [x] 4.3d2b Damage, block and HP relics (17)
      Done: 16 left `PENDING` (152 to 136): Cloak Clasp, Orichalcum, Screaming Flagon, Parrying
      Shield, Sturdy Clamp, Miniature Cannon, Tungsten Rod, Beating Remnant, Lizard Tail, Meat on
      the Bone, Gremlin Horn, Lava Lamp (combat half), The Abacus, Unceasing Top, Vambrace and
      Chemical X. Mystic Lighter needs enchantments and moved to 4.3e. New: the damage pipeline
      split (`Creature::absorb_block`, `lose_hp_decimal`, `Combat::relics_modify_hp_lost`,
      `resolve_death`), `TurnPhase`, `BlockSource`, the very-early and after-side turn-end hooks, the
      empty-hand check, shuffle, X-value and early-victory hooks. Tests:
      `nothing_is_pending_for_step_4_3d2b` in `relic_coverage.rs` (the acceptance test) and
      `relics_4_3d2b.rs` (48).
    - [x] 4.3d2c Card-play counter and exhaust relics (20)
      Done: all 20 left `PENDING` (136 to 116): Art of War, Burning Sticks, Game Piece, Ghost Seed,
      Intimidating Helmet, Joss Paper, Kunai, Kusarigama, Letter Opener, Mummified Hand, Nunchaku,
      Ornamental Fan, Pen Nib, Permafrost, Pocketwatch, Rainbow Ring, Ripple Basin, Shuriken, Tuning
      Fork and Unsettling Lamp. New: relic hooks at `BeforeCardPlayed` and `AfterCardPlayed` (with
      `PlayCtx::energy_value`), `Combat::added_keywords` and `has_keyword`, `apply_power_from` (a
      power's card source) and the relic multiplier in `modify_damage`. A temporary Strength power
      (Setup Strike, Mangle) now applies its Strength after the amount modifiers, as in the game.
      Tests: `nothing_is_pending_for_step_4_3d2c` in `relic_coverage.rs` (the acceptance test) and
      `relics_4_3d2c.rs` (50).
  - [x] 4.3d3 Ancient and Event relics (80 in `PENDING`; Neow offers them in Act 1). The 31 Silent,
    Defect, Regent and Necrobinder relics belong to 4.7 and Bronze Scales to 4.4. Split by hook
    family. Divine Destiny, Infused Core, Phylactery
    Unbound and Byrdpip re-pin to 4.7, Delicate Frond and Sozu to 4.3d4 (6 of the 80)
    - [x] 4.3d3a Run-side and end-of-combat relics (17): 15 `NoEffect` for 6.2, Black Blood and
      Chosen Cheese modelled; new `relics_after_combat_end` hook, run by `settle` before the victory
      hooks. `AfterCloned` joins `OUT_OF_COMBAT_HOOKS`. Tests: `nothing_is_pending_for_step_4_3d3a`
      in `relic_coverage.rs` (the acceptance test) and `relics_4_3d3a.rs` (8)
    - [x] 4.3d3b Combat start and max energy relics (20): 14 modelled (`BeforeCombatStart`,
      turn-1 hooks, `ModifyMaxEnergy` for seven, Spiked Gauntlets' cost modifier, Dazed into the
      draw pile at a random place, `Combat::with_gold` for Seal of Gold, `with_marked_room` for Fur
      Coat); the run-side halves are `NoEffect` for 6.2. Tests: `nothing_is_pending_for_step_4_3d3b`
      in `relic_coverage.rs` (the acceptance test) and `relics_4_3d3b.rs` (20)
    - [x] 4.3d3c Turn start, draw and block relics (20): all modelled (relic `ShouldDraw` with the
      `draw_one` hand-draw fix, the Confused power, hand-draw modifiers, Radiant Pearl, Jeweled Mask
      and Crossbow, Choice's Paradox and Toasty Mittens with a turn-start choice on turn 2 and later).
      Tests: `nothing_is_pending_for_step_4_3d3c` in `relic_coverage.rs` (the acceptance test) and
      `relics_4_3d3c.rs` (32)
    - [x] 4.3d3d Card play, damage and block relics (15): all modelled (Velvet Choker's `ShouldPlay`,
      Brilliant Scarf's late cost modifier, Throwing Axe's play count, `AfterBlockBroken` for Hand
      Drill, The Boot with the dealer in `relics_modify_hp_lost`, Pael's Legion, Music Box, Razor
      Tooth, Biiig Hug, History Course with dupes and an auto-pre-play turn-start step, and the
      five simple counters). Tests: `nothing_is_pending_for_step_4_3d3d` in `relic_coverage.rs` (the
      acceptance test) and `relics_4_3d3d.rs` (29)
    - [x] 4.3d3e Turn structure relics (2): Pael's Eye (an extra player turn: the turn number
      moves, the round does not, the enemy side is skipped) and Whispering Earring (Vakuu's
      auto-played first turn, up to 13 cards, `TurnStartStep::Vakuu`), split from 4.3d3d. The
      history's "this turn" checks now compare the turn number too. Tests:
      `nothing_is_pending_for_step_4_3d3e` in `relic_coverage.rs` (the acceptance test) and
      `relics_4_3d3e.rs` (18)
  - [x] 4.3d4 Potions: `use_potion`, targeting, `AfterPotionUsed`. 65 potions, so it splits like
    4.3d3. Delicate Frond moved from 4.3d4 to 4.3d4d; the 12
    Silent, Defect, Regent and Necrobinder potions re-pin to 4.7 and Deprecated Potion is skipped
    - [x] 4.3d4a Belt, using a potion and the simple potions (21), plus Belt Buckle, Reptile
      Trinket, Petrified Toad and Sozu. `PotionDb`, `PotionEffectDb` (`effects/potions.toml`),
      `Combat::with_potions`, `use_potion`, `discard_potion`, `try_to_procure`; `PlayCtx` holds a
      `PlaySource` (card or potion); Temporary Dexterity and `Op::HealPercentMaxHp`. Tests:
      `nothing_is_pending_for_step_4_3d4a` in `potion_coverage.rs` and `relic_coverage.rs` (the
      acceptance tests) and `potions_4_3d4a.rs` (43)
    - [x] 4.3d4b Potions that need new powers (12): Liquid Bronze, Lucky Tonic, Mazaleth's Gift,
      Regen, Clarity, Radiant Tincture, Stable Serum, Duplicator, Gigantification, Beetle Juice,
      Powdered Demise, Ship in a Bottle. The 12 powers (Thorns, Buffer, Ritual, Regen, Clarity,
      Radiance, Retain Hand, Duplication, Gigantification, Shrink, Demise, Block Next Turn) and
      their hooks. Tests: `nothing_is_pending_for_step_4_3d4b` in `potion_coverage.rs` (the
      acceptance test) and `potions_4_3d4b.rs` (25)
    - [x] 4.3d4c Potions that make or pick cards (15): Attack, Skill, Power, Colorless, Orobic
      Acid, Liquid Memories, Droplet of Precognition, Touch of Insanity, Ashwater, Gambler's Brew,
      Bottled Potential, Glowwater, Snecko Oil, Distilled Chaos, Soldier's Stew. Eight new ops
      (`choose_generated_card`, `choose_from_pile`, `choose_any_from_hand`, `hand_to_draw_bottom`,
      `shuffle`, `randomize_hand_costs`, `add_replay_to_tagged`, and `free_this_combat` on
      `choose_from_hand`), six new choice kinds and a pick range per kind. Tests:
      `nothing_is_pending_for_step_4_3d4c` in `potion_coverage.rs` (the acceptance test) and
      `potions_4_3d4c.rs` (33)
    - [x] 4.3d4d Potion generation and special potions (4): Entropic Brew, Fairy in a Bottle, Foul
      Potion, Ambergris, plus the relic Delicate Frond. The potion `pool_index` (dump, extractor,
      schema), the `combat_potion_generation` stream and `Rng::next_float` (with game vectors),
      `PotionDb::generation_options` and `roll_potion`, `Op::FillBeltWithRandomPotions`,
      `Target::AllCreatures`, a `ShouldDie` pass before Lizard Tail in `resolve_death`, and Ambergris
      as the first power to ask for an extra turn. Tests: `nothing_is_pending_for_step_4_3d4d` in
      `potion_coverage.rs` and `relic_coverage.rs` (the acceptance tests) and `potions_4_3d4d.rs`
      (37)
- [x] 4.3e Enchantments in combat: all 23 enchantments (21 with a hook that fires in a fight) and Mystic
  Lighter (+9 to an enchanted card's powered attack). New: `enchantments.json` (ModelDump
  `EnchantmentDump.cs`, `bot/extract/enchantments.py`, schema, `python -m bot.extract enchantments`),
  `sim/src/enchantment.rs` (`EnchantmentDb`, `Enchanted`, `EnchantmentInstance`,
  `enchantment_hook_coverage`), `Combat::with_enchantments` and a uid-keyed side table (so
  `CardInstance` gains no field), and `combat/enchantment_hooks.rs`: damage and block before every
  other listener, extra plays, keywords and Tezcatara's cost, the enchantment's `OnPlay` and
  `AfterCardPlayed`, Imbued's bottom-of-pile start and first-turn auto-play, Slither's draw roll,
  Slumbering Essence's `BeforeFlush`, Perfect Fit's shuffle order, and copies and transforms. Tests:
  `enchantment_coverage.rs` and `nothing_is_pending_for_step_4_3e` in `relic_coverage.rs` (the
  acceptance tests) and `enchantments_4_3e.rs` (53)
- [x] 4.4 Monsters and intents for Act 1: all 51 monsters of Overgrowth and Underdocks (weak, normal,
  elite and boss fights), so it splits like 4.3d. Test:
  `monster_coverage.rs` with an empty `PENDING`, and no `TODO(4.4)` left in `sim/`
  - [x] 4.4a Monster engine and 19 plain monsters (the 18 below and Nibbit): `MonsterDb` and its
    Ascension variants, the `niche` HP roll and the `monster_ai` stream (`NextFloat(max)` and the unique
    HP pick checked against game vectors), `MoveMachine` (a port of the game's state machine),
    `effects/monsters.toml` and its loader, `Combat::with_monsters`, the enemy turn, `Combat::intents`
    and `next_move`; the Ruby Raiders (5), the four slimes, Mawler, Flyconid, Fuzzy Wurm Crawler,
    Shrinker Beetle (Shrink goes with its applier), Haunted Ship, Sludge Spinner, both Cultists and
    Toadpole; Bronze Scales; Thrash's preview takes the exhausted card as its source. Tests:
    `monster_coverage.rs` (6: every Act 1 monster is modelled or pending, and `nothing_is_pending_for_step_4_4a`,
    the acceptance tests) and `monsters_4_4a.rs` (38), `nothing_is_pending_for_step_4_4` in
    `relic_coverage.rs`
  - [x] 4.4b Monster powers and start-of-fight setup (10 monsters: Inklet, Vine Shambler, Slithering
    Strangler, Snapping Jaxfruit, Cubex Construct, Corpse Slug, Fossil Stalker, Punch Construct, Seapunk,
    Sewer Clam): a monster's `setup` (`AfterAddedToRoom`, before the relics' combat start), encounter
    flags and `start` rows, `Amount::Flag` and `IfAscension`, `LowerHp`; the powers Artifact, Slippery,
    Tangled (with the Entangled affliction side table and cost modifiers in power order), Constrict,
    Ravenous (with `MoveMachine::stun`) and Suck; an enemy's Plating at both turn boundaries. Tests:
    `monster_coverage.rs` (8, with `nothing_is_pending_for_step_4_4b`), `monsters_4_4b.rs` (69),
    5 stun tests in `machine.rs`, 8 loader tests in `effect.rs`
  - [x] 4.4c1 Spawns, removal and minions (4 monsters: Fogmog and Eye With Teeth, Living Fog and Gas
    Bomb): add a monster mid-fight, the game's slot order, removal after death, Minion, Illusion's
    revive, Smoggy and Smog, `AfterCreatureAddedToCombat` for relics. Tests: `monsters_4_4c1.rs`
    (15), `monster_coverage.rs` (`nothing_is_pending_for_step_4_4c1`), 2 revive tests in `machine.rs`,
    2 loader tests in `effect.rs`
  - [x] 4.4c2 Rats and gremlins (4 monsters: Two-Tailed Rat, Gremlin Merc, Fat Gremlin, Sneaky
    Gremlin): lambda weights (`weights` in `monsters.toml`, the predicate in code), monster counters
    (flag `defaults`, `add_flag`, `raise_shared_flag`), the `"last"` summon slot, Surprise, Thievery and
    Heist (one instance each), escape (`Combat::escaped`, `in_room`, `targetable`) and stolen and
    returned gold. Tests: `monsters_4_4c2.rs` (24), `monster_coverage.rs`
    (`nothing_is_pending_for_step_4_4c2`), 8 loader tests in `effect.rs`, 1 in `power.rs`
  - [x] 4.4d Act 1 elites (7 monsters: Bygone Effigy, Byrdonis, Phantasmal Gardener, Phrog Parasite,
    Skulking Colony, Terror Eel, Wriggler): the powers Slow, Territorial, Skittish, Hardened Shell
    (a `ModifyHpLostBeforeOstyLate` pass in `deal_damage`), Shriek and Infested; slot-name conditions
    (`MonsterCond::Slot`), `MoveMachine::stun_into` (a stun that names its next move), spawn flags
    (`Wriggler.StartStunned`), a monster's Vigor in `enemy_attack`, Infested's four Wrigglers and the
    `STOPS_COMBAT_ENDING` list. Tests: `monsters_4_4d.rs` (21), `monster_coverage.rs`
    (`nothing_is_pending_for_step_4_4d` and the slot-literal check), 2 `stun_into` tests in `machine.rs`,
    2 slot-condition tests in `effect.rs`
  - [x] 4.4e1 Act 1 bosses, first half (Kin Follower, Kin Priest, Vantom, Soul Fysh, Lagavulin Matriarch):
    the roll moves into the turn start (`begin_turn`), a move counts as performed before its effects
    (`MoveMachine::begin_move`/`end_move`; a mid-move stun now costs a turn), `has_power`/`lacks_power`
    conditions, Intangible (the damage cap) and Asleep, `add_cards` into the draw pile at a random place.
    Tests: `monsters_4_4e.rs` (13), `monster_coverage.rs` (`nothing_is_pending_for_step_4_4e1`), 1
    `begin_move` test in `machine.rs`, 2 power-condition tests in `effect.rs`
  - [x] 4.4e2 Act 1 bosses, second half (Ceremonial Beast, Waterfall Giant): `MoveMachine::force_state`, the
    ops `heal`, `set_flag` and `spend_power_into_flag`, `intent_damage` (state-driven intent numbers, and a
    DeathBlow intent powered like an attack), Plow, the Ringing affliction, and Steam Eruption's revive
    (HP 999999999, forced ABOUT_TO_BLOW_MOVE, kept in the room, stops the fight from ending); ends 4.4
    (`PENDING` is empty, no `TODO(4.4` is left in `sim/`). Tests: `monsters_4_4e.rs` (22), `monster_coverage.rs`
    (`nothing_is_pending_for_step_4_4e2`), 2 `force_state` tests in `machine.rs`, 4 loader tests in
    `effect.rs`
- [x] 4.5 Differential test: replay logged live Act 1 fights in the sim — test: at least 99% of
  steps agree for Ironclad (the first character); every divergence is logged with its step. Split into
  three PRs (live fights need the mod to expose what the bridge hides, so the recorder comes first):
  - [x] 4.5a Snapshot and recorder: the mod's `GET /api/v1/combat_snapshot` (run RNG streams, deck in order,
    relics, monsters with rolled HP) and `debug` fields (true draw order, piles, all powers, each enemy's
    slot and move id); run logs schema 2 (`combat_start`); `bot.tools.record_fights` (record and export);
    `sim/src/replay.rs` (`Fight`, `Dbs`, `setup`, `SlotMap`, `view_of_sim`, `view_of_logged`),
    `Rng::from_game_state`, `MonsterSpawn::hp`. 38 recorded fights in `sim/tests/fixtures/v0.111.1/fights/`
    (31 hallway, 4 elite, 3 boss). Test: `differential_4_5a.rs` (a sim fight built from the snapshot opens with
    the logged hand, draw order, HP, energy and first moves in all 38; one known divergence, Cubex's opening
    Block); the RNG loader is checked against the game's DLL in `rng_matches_game.rs`
  - [x] 4.5b Replay and compare: step each fight through its logged actions, compare the sim with the next
    logged state (player, hand, draw order, enemies by `combat_id`, powers, move ids, outcome), and log every
    divergence with its fight and step to `results/v0.111.1/differential-4.5.txt` — test: the agreement
    rate is reported and every divergence is listed; the 99% assert waits for 4.5c. Built as
    `replay::replay_fight`, `render_report`, `ReplayAction`, `SlotMap::learn`, `diff`; test
    `sim/tests/differential_4_5.rs` (4 tests) and 5 unit tests in `replay.rs`; first result 383 of 674
    comparisons agree (56.8%), 18 of 38 fights fully
  - [x] 4.5c1 Recorder fix and re-record: every bridge state carries `actions_running`
    (`ActionExecutor.IsRunning`) and the client waits for it to clear, so a state is never read
    mid-action; fixtures are schema 2, re-recorded (41 Act 1 fights from 5 runs, agent seeds 4500 to
    4504, 2.1 MB), the played-card allowance is deleted; Cubex Construct's opening Block (lost in the
    game: `GainBlock` is skipped before `IsInProgress`), Friendship (card, power, `Amount::Negated`)
    and Stone Cracker's pick among equal copies are fixed. Agreement 56.8% to **89.2%** (795 of 891,
    34 of 41 fights to the end); the floor is asserted at 89% and `docs/BRIDGE.md` ("Findings from step 4.5c")
  - [x] 4.5c2 Fix the divergences `results/v0.111.1/differential-4.5.txt` lists until at least 99% of
    comparisons agree, settle the `TODO(4.5)` items, raise the assert to 0.99 and tick 4.5. Three causes
    covered the 7 first divergences: a reshuffle must leave tied cards where .NET's `List.Sort` does
    (`rng::dotnet_sort_by`, a port of the introsort checked against vectors from the game's runtime), Ultimate
    Strike had no program, and the replay must not apply a click the game ignored. 10 more recorded runs
    (78 fights) added Neow's Fury, The Gambit, the encounter slots and the multi-card selection screens.
    **100% of 2312 comparisons (Wilson 99.8% to 100.0%), 119 of 119 Act 1 fights**; the assert is 99%. The
    `TODO(4.5)` items the fights show are settled, the rest are `TODO(4.7)`
- [x] 4.6a Python bindings (PyO3/maturin), `sim/py/`, module `sts2_sim` (not `sim`, which the repo's
  `sim/` directory would shadow): `Combat.from_fixture` builds a recorded fight, with stepping,
  views and `replay_fight` — test: a fixture converts and steps
  (`bot/tests/test_sim_bindings.py`)
- [x] 4.6b `sts2_sim.Combat.from_live_state(state, snapshot, seed, dbs)`: a mid-fight state from the
  bridge, plus the fight's `GET /combat_snapshot` for what the state lacks (encounter, room, monster
  flags, potion slots, enchantments). Cards come from the mod's `debug` block, the draw pile is
  shuffled with the caller's seed and the RNG streams are seeded from it (the true order is never
  used) — test: every player-turn fixture state rebuilds and matches `view_of_logged` (draw pile as
  a multiset), then steps (`sim/tests/live_state_4_6b.rs`, `bot/tests/test_sim_bindings.py`)
- [ ] 4.7 Remaining characters (Silent, Defect, Regent, Necrobinder, in that order), Acts 2 to 4 and bosses,
  to the same 99% agreement. v0.111.1 has no Act 4: Overgrowth and Underdocks are Act 1, Hive is Act 2 and
  Glory is Act 3, and a run ends after the Act 3 boss. Acts first (with Ironclad, which needs no new player
  mechanic), then one character at a time. The floor is asserted per (character, act) group: a group is
  added to `sim/tests/fixtures/<version>/asserted_groups.json` in the PR that first reaches 99%. Each
  sub-step may split again when it starts:
  - [x] 4.7a Infrastructure: the recorder takes `--character` and exports every act (fixture schema 3 adds
    `act`; schema 2 files read as Act 1), keeps orbs, stars and pets in each state; card and potion pools come
    from the data (`replay::pools_of`, `CardDb::character_pool`, `PotionDb::character_pool`); the differential
    test is `differential.rs` and judges each (character, act) group (`asserted_groups.json`, `Group`,
    `floor_failures`; a fight the sim cannot build is listed under "Not built" and counts toward no group); a
    logged orb, star or pet diverges while the sim models none; coverage lists re-tagged (57 monsters pinned
    to 4.7b1 to b5, `card_coverage.rs` for the other characters' cards, relics and potions to 4.7d to g).
    Test: `sim/tests/differential.rs` (`every_asserted_group_agrees_on_at_least_99_percent_of_its_steps`,
    only (IRONCLAD, 1) asserted: still 2312 of 2312). No new fixtures; 4.7b1 records them
  - [ ] 4.7b1a Hive weak and normal monsters with plain mechanics (11: Bowlbug Egg, Nectar and Silk, Chomper,
    Exoskeleton, Hunter Killer, Louse Progenitor, Myte, Parafright, Spiny Toad, The Obscura) and the Ironclad
    Act 2 and 3 recordings; needs Hard To Kill, Tender and Curl Up. Test: `nothing_is_pending_for_step_4_7b1a`
  - [ ] 4.7b1b Hive stun, hatch and theft family (6: Bowlbug Rock, Slumbering Beetle, Tunneler, Ovicopter, Tough
    Egg, Thieving Hopper). Test: `nothing_is_pending_for_step_4_7b1b`
  - [ ] 4.7b2 Hive elites and bosses (9); asserts (IRONCLAD, 2)
  - [ ] 4.7b3 Glory weak and normal monsters (16)
  - [ ] 4.7b4 Glory elites and bosses (9); asserts (IRONCLAD, 3)
  - [ ] 4.7b5 Event fights (6 monsters)
  - [ ] 4.7c1 Colorless cards (63); 4.7c2 event, token and quest cards
  - [ ] 4.7d Silent (cards, Poison, Sly, Shiv, 7 relics, 3 potions); asserts (SILENT, 1 to 3)
  - [ ] 4.7e Defect (the orb engine, cards, 8 relics, 3 potions); asserts (DEFECT, 1 to 3)
  - [ ] 4.7f Regent (stars, Forge, Sovereign Blade, cards, 8 relics, 3 potions); asserts (REGENT, 1 to 3)
  - [ ] 4.7g Necrobinder (Osty as a pet, Summon, Doom, Souls, cards, 8 relics, 3 potions); asserts
    (NECROBINDER, 1 to 3) and ticks 4.7: every group asserted, every pending list empty, no `TODO(4.7` in `sim/`
- [ ] 4.8 Phase 4 audit

## Phase 5: Combat search
- [ ] 5.1 Turn-level beam search over card play orders with a hand-tuned evaluator — test:
  beats 3.1 on sim fights from fixed seeds
- [ ] 5.2 Determinized MCTS across turns (sampled draws and monster moves) — test: beats 5.1
- [ ] 5.3 Live combat agent: build the sim state from the bridge each turn, search, play — test:
  live win rate beats the Phase 3 baseline
- [ ] 5.4 Phase 5 audit

## Phase 6: Learned decisions and self-play
- [ ] 6.1 Feature-based card and relic encoder (stats, keywords, effect tokens, local text
  embedding) — test: a buffed card's vector changes only in the changed fields
- [ ] 6.2 Whole-run sim: map, rewards, shop, rest, events, so self-play runs with no game
- [ ] 6.3 Run value model (deck as a set: Deep Sets or a small transformer) predicting P(win)
  from deck, relics, HP, gold, floor — trained first on Phase 3 to 5 logs
- [ ] 6.4 Self-play loop: sim runs → train → evaluate; model checkpoints version-tagged
- [ ] 6.5 Learned combat evaluator replaces the hand-tuned one in search
- [ ] 6.6 Ascension curriculum: raise the level when the win rate passes a threshold, all
  characters
- [ ] 6.7 Phase 6 audit

## Phase 7: Patch pipeline
- [ ] 7.1 `bot patch` command: detect a new `release_info.json`, extract, diff, write a report
- [ ] 7.2 Sim update checklist from the diff (including a grep of the decompiled code for relic
  classes read outside `Models.Relics`, to refresh `CODE_ELSEWHERE` in
  `sim/tests/relic_coverage.rs`); the differential test re-runs on fresh live logs
- [ ] 7.3 Fine-tune from the last checkpoint with self-play weighted toward changed content;
  promotion gate (the new model must beat the old one at each Ascension, on fixed seeds)
- [ ] 7.4 Phase 7 audit; dry run of the whole pipeline on a real patch

## Known risks
- **Early Access patches** change content and can break STS2MCP. We target the Steam public
  branch (now v0.111.1, which auto-updated from v0.107.1 on 2026-11-16 and broke the bridge mod, which
  we then forked into `mod/`), which updates less often than the beta (v0.113.1 on 2026-11-14).
  Mitigation: Phase 7, a frozen game copy, and version tags.
- **Hidden state:** the bridge may not expose the draw order, RNG or monster AI state. The sim
  then has to sample them, and exact replay is only possible if our own mod can read them (1.1).
- **Live speed:** real-game runs are slow (animations), so learning happens in the sim, and the
  live game is for evaluation and differential tests. Measured in 1.3 with Instant Mode on: 10
  random Ironclad runs took about 13 minutes (around 1.3 minutes per run, short runs); a 3.3 eval
  of many runs per character will take hours.
- **Selection screens can wedge.** `select_card` toggles and the state has no "selected" flag;
  an enchant screen ignored `confirm_selection` after extra toggles (1.3). Every smarter agent
  must pick deliberately on these screens (see `RandomAgent`) and fail fast.
- **Sim fidelity is the main time sink.** Keep it data-driven, and let the differential test,
  not reading code, decide what is correct.
- **ToS and redistribution:** decompiled code and extracted data stay private.
