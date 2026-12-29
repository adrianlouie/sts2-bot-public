# Glossary

Terms the code and docs use.

**Run**: one game from Neow to death or victory. **Act**: a map segment that ends in a boss.
**Floor**: one map node. **Ascension (A0, A1, ...)**: the difficulty modifiers, stacked.

**Intent**: what a monster shows it will do this turn (attack for N, block, buff, debuff).
**Power**: a lasting combat effect (Strength, Vulnerable, Weak, ...). **Status / Curse**: junk cards
added to the deck or piles.

**Piles**: draw, hand, discard, exhaust. **Energy**: the per-turn resource cards cost.

**Bridge**: the mod plus `bot/bridge/`, the only path between the bot and the live game.
**Screen**: the game's current decision type (combat, hand select, card reward, map, shop, event,
rest, ...). Each screen has its own legal actions.

**Game version**: `version` from `release_info.json` (for example `v0.107.1`). It tags every data
file, log, checkpoint and result.

**Run log**: the JSONL file one run leaves under `runs/<game version>/` (`bot/runlog.py`): the raw
state, legal actions and chosen action of every step. It reloads into typed states.

**Extractor**: code that turns the decompiled game into `data/<version>/*.json`. **Diff report**:
what changed between two versions' data: numbers, new, removed, new mechanic.

**Dynamic var**: a named number on a card or relic (`DamageVar`, `BlockVar`,
`PowerVar<VulnerablePower>`, ...), the game's `DynamicVar`. Upgrades change them. Rules text refers
to them by name, as in `{Damage:diff()}`. **Hook**: a method a model overrides to react to the game
(`OnPlay`, `AfterCardDrawn`, ...). `overrides` in the data lists them, so it shows which items need
hand-written sim effects. **ModelDump**: the C# tool that reads the models from `sts2.dll`.

**Intent**: what a monster shows it will do next (attack, defend, buff, ...), the game's
`AbstractIntent`. **Move graph**: a monster's AI as a graph of *move* states (a move and its
intents), *random* states (a weighted pick with repeat rules) and *conditional* states (the first
true condition wins), the game's `MonsterMoveStateMachine`. **Variant**: the values of a monster or
encounter from an Ascension upward, until the next variant starts. **`in_act_pool`**: whether an act
can spawn the monster or encounter; summons and event-only ones are not in it. **Lambda ref**: a
branch condition or weight that is a C# lambda, recorded as what it reads and its literals because
it cannot be run without a fight.

**Simulator (sim)**: the Rust reimplementation of the rules. **Differential test**: replaying a
logged live fight in the sim and failing at the first step where the two disagree.

**Evaluator**: a function scoring a combat state for search. **Value model**: a learned P(win)
for a run state, used for out-of-combat choices. **Determinization**: fixing the hidden draw order
and monster rolls to one sample so search can treat the future as known.

**Promotion gate**: a new model replaces the old one only if it wins more on fixed seeds at each
Ascension, beyond the 95% Wilson interval.

**Patch report**: the output of `bot.extract diff`: for two game versions, the new and removed items,
the changed numbers, properties and hooks, and the new mechanics. The first step of the patch pipeline.
