# Credits

Mods, tools, papers and other bots this project builds on. Code here is written from scratch
unless a file says otherwise. If code is ever copied from a source below, that file must carry the
source's licence notice.

## Game and mods
- **Slay the Spire 2**, MegaCrit. Game rules in `sim/` are reimplemented from observed behaviour
  and from reading the decompiled game; no game code or assets are committed.
- **STS2MCP**, Gennadiyev (github.com/Gennadiyev/STS2MCP, MIT, copyright Yikun Ji). Vendored and
  patched in `mod/` (see `mod/README.md`, licence in `mod/LICENSE`). The localhost
  REST API used as the bridge. Forked at commit `55e0648` (v0.4.0), patched for game v0.111.1, and
  built from `mod/` into the game's `mods/` folder.
- **ModTemplate-StS2** and **BaseLib**, Alchyr. Mod structure and setup, if we write our own mod.
- **Harmony / HarmonyX** (pardeike; BepInEx). Runtime patching inside the game.

## Tools
- **ILSpy** (icsharpcode, MIT). Decompiling `sts2.dll` for the extractor.
- **GDRE Tools** (MIT). Not needed so far: the `.pck` directory is read in pure Python
  (`bot/extract/pck.py`), written from the format as Godot documents it, no code copied.
- **Harmony / 0Harmony** (pardeike, MIT). Ships with the game; `tools/ModelDump` references it
  to stub one localization call so models load without the engine. Not redistributed.

- **xxhash-rust** (DoumanAsh, BSL-1.0). The xxHash64 the game uses to turn a seed string and a
  stream name into a seed (`sim/src/rng.rs`). A dependency of `sim/`, not copied.
- **serde** and **serde_json** (MIT or Apache-2.0). Reading `data/<version>/cards.json` in `sim/`.
- **toml** (the toml-rs developers, MIT or Apache-2.0). Reading the hand-written card effect files
  `sim/effects/<character>.toml`. A dependency of `sim/`, not copied.
- **PyO3** (PyO3 Project, MIT or Apache-2.0), **pythonize** (David Hewitt and contributors, MIT) and
  **maturin** (PyO3 Project, MIT or Apache-2.0). The Python bindings of the simulator
  (`sim/py/`, plan step 4.6). Dependencies, not copied.

## Prior art (Slay the Spire 1)
- **CommunicationMod**, ForgottenArbiter, and **spirecomm**: the state/action protocol design.
- **sts_lightspeed**, gamerpuppy: a fast simulator with tree search, the model for `sim/`.
- **bottled_ai**, xaved88: heuristic scoring for card picks and combat.

## Methods
- Xoshiro256** and SplitMix64 (Blackman and Vigna, public domain, prng.di.unimi.it). The game's
  `MegaRandom` is this generator; `sim/src/rng.rs` reimplements it from the algorithm and the
  decompiled `MegaRandom`, and tests it against vectors from the game's own DLL.
- .NET's introsort (dotnet/runtime, `ArraySortHelper<T>`, MIT, (c) .NET Foundation and Contributors).
  `sim/src/rng.rs` (`dotnet_sort_by`) ports it step by step, because the game's `List.Sort` decides
  where equal cards land in a reshuffled pile; tested against vectors from the game's own runtime.
- Determinized MCTS (Cowling, Powley and Whitehouse, "Information Set Monte Carlo Tree Search",
  IEEE TCIAIG 2012), for combat with hidden draws (step 5.2).
- Deep Sets (Zaheer et al., NeurIPS 2017), for the deck-as-a-set value model (step 6.3).
