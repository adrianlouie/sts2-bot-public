# Setup: game, mods and tools

Everything needed to build and run the bot on this Mac, and where each piece comes from.
Checked 2026-11-16 against the installed game, **v0.111.1** (commit `cc1f9462`, released
2026-11-13), on the Steam public branch. Steam auto-updated it from v0.107.1 on 2026-11-16 and
that broke the bridge mod (`docs/BRIDGE.md`), so a frozen copy now lives in `game-backup/`.

## The game

- Installed through Steam at
  `~/Library/Application Support/Steam/steamapps/common/Slay the Spire 2/SlayTheSpire2.app`.
- The version is in `Contents/Resources/release_info.json`. Log it with every run.
- Game assemblies, which mods compile against (Apple Silicon build):
  `Contents/Resources/data_sts2_macos_arm64/sts2.dll`, `0Harmony.dll`, `GodotSharp.dll`.
- **Mods folder:** `Contents/MacOS/mods/` (created in step 1.1). In Finder,
  right-click the app → Show Package Contents to reach it.
- Enable mods in game: Settings → Mods, and accept the consent dialog on first launch.
- **Freeze the version while training:** in Steam, game Properties → Updates → "Only update this
  game when I launch it", and keep a dated copy of the `.app` (`game-backup/<version>/`, git-ignored;
  v0.111.1 is there, v0.107.1 was not kept). **Do this now: auto-update is still on.** A Steam "verify files" or an update
  can wipe the `mods/` folder, so reinstall the mods after either.
- STS2 is in Early Access, and MegaCrit has no formal modding API yet. Everything below is
  community-made and can break on any patch.

## Mods

| Mod | What it gives us | Where | Licence |
|---|---|---|---|
| **STS2MCP** (Gennadiyev) | **Our Phase 1 bridge.** A localhost REST API on port 15526: `GET /api/v1/singleplayer` returns the full state (JSON or markdown), and `POST` with an `action` plays it: `play_card`, `use_potion`, `end_turn`, `choose_map_node`, `select_card_reward`, `shop_purchase`, `choose_event_option`, `choose_rest_option`, and others. The MCP server that ships with it is optional, and **we don't use it**. We call the REST API directly, so no LLM is involved. | [github.com/Gennadiyev/STS2MCP](https://github.com/Gennadiyev/STS2MCP) (Releases). API docs: `docs/raw-full.md` in that repo. | MIT |
| **BaseLib** | Shared modding library many mods depend on. Only needed if we write our own mod. | Linked from the ModTemplate wiki below | see repo |
| **RitsuLib** (BAKAOLC) | Alternative framework: lifecycle hooks, Harmony helpers, persistence. Reference only. | [github.com/BAKAOLC/STS2-RitsuLib](https://github.com/BAKAOLC/STS2-RitsuLib) | see repo |
| **SLS2Mods** (luojiesi) | QuickRestart and UndoAndRedo are useful while debugging the bridge. They are also small examples of Harmony patches. | [github.com/luojiesi/SLS2Mods](https://github.com/luojiesi/SLS2Mods) | see repo |

Install the bridge mod from **our fork in `mod/`** (upstream 0.4.0 does not load on v0.111.1):
build and copy as in `mod/README.md`, with `mod_manifest.json` renamed to `STS2_MCP.json`. Restart
the game (mods load only at startup), enable it, then check the log says `Loaded 1 mods` and:

```bash
curl -s http://localhost:15526/api/v1/singleplayer
```

"Connection refused" means the mod did not load, or the game is closed: read
`~/Library/Application Support/SlayTheSpire2/logs/godot.log` for `Exception thrown while loading
mod`. Verified on v0.107.1 in step 1.1 and again on v0.111.1 with our fork; see `docs/BRIDGE.md` for what it exposes and its
quirks. A modded game uses its own save tree, `modded/profileN/`, and the bot uses profile 2.

**Developer console:** setting `"full_console": true` in the account's `settings.save` (game
closed, keep a backup) enables the console on the backtick key; `unlock all` unlocks every
character, card and Ascension on the active profile. It is a debug switch: remove the line to turn
it off.

**Mod safety:** a mod is arbitrary code that runs inside the game. Download only from the GitHub
release pages above, read the source of anything you install, and prefer building from source.

## Other STS2 bot projects (reference only, LLM-based, not used)

These read the game state the same way but let a cloud LLM decide. They are useful for seeing
how others parse state, but they don't fit our "no external APIs" rule:

- ForeverVirus/Slay_The_Spire_2_AIBot
- CharTyr/STS2-Agent
- SAOCSB/slaythespire_ai (SpirePilot)

## Writing our own mod (only if STS2MCP falls short)

- **Template and docs:** [Alchyr/ModTemplate-StS2 wiki](https://github.com/Alchyr/ModTemplate-StS2/wiki)
  (Initial Setup, Decompiling, BaseLib). The fan wiki's hub
  [Slay the Spire 2: Modding Tutorials](https://slaythespire.wiki.gg/wiki/Slay_the_Spire_2:Modding_Tutorials)
  is mostly unwritten so far.
- **Minimal example:** [jiegec/STS2FirstMod](https://github.com/jiegec/STS2FirstMod).
- **Format:** a mod is a compiled DLL plus a JSON manifest, and on the stable branch a Godot `.pck`
  as well. You need the Godot editor (MegaCrit's fork of 4.5.1, .NET build) only to export that
  `.pck`.
- **Help:** the #sts2-modding channel on the official Slay the Spire Discord.

## Decompiling (for the extractor and for checking sim rules)

- **ILSpy command line:** the latest `ilspycmd` needs a newer .NET than 9, so install
  `dotnet tool install -g ilspycmd --version 9.1.0.7988`. That build targets .NET 8, so run it with
  `DOTNET_ROLL_FORWARD=Major` and `~/.dotnet/tools` on `PATH`. Then
  `ilspycmd -p -o decompiled/<version> <path>/sts2.dll` (about 20 s; 3,424 files).
  Use the `data_sts2_macos_arm64` DLL. Output goes to `decompiled/`, which is in
  `.gitignore`. Never commit it.
- **ModelDump** (`tools/ModelDump`, ours): a .NET 9 console app built against the game's DLLs
  (`dotnet build tools/ModelDump -c Release`, 0 warnings; `STS2DataDir` overrides the game folder).
  `uv run python -m bot.extract cards-relics` builds and runs it for you. It needs the game
  installed, not running.
- **GDRE Tools** ([github.com/GDRETools/gdsdecomp](https://github.com/GDRETools/gdsdecomp)) is not
  needed for rules text: `bot/extract/pck.py` reads the `.pck` directly. Use it only for assets
  such as images.
- **sts2-modding-mcp** (elliotttate) has game-data query tools for Claude Code. It runs locally,
  but treat it as a convenience, not a dependency.

## Toolchain on this Mac

| Tool | Status 2026-11-15 | Install |
|---|---|---|
| .NET SDK 9 | installed (9.0.304) | — |
| uv | installed (0.10.6) | — |
| Python | 3.13.7 | via uv |
| gh | installed | — |
| Rust | installed (1.100.0, stable, with clippy and rustfmt) | `brew install rustup && rustup default stable`; add `$(brew --prefix rustup)/bin` to `PATH` |
| maturin | — | `uv tool install maturin` (step 4.6) |
| ilspycmd | installed (9.1.0.7988) | `dotnet tool install -g ilspycmd --version 9.1.0.7988`; needs `DOTNET_ROLL_FORWARD=Major` |
| JetBrains Rider (optional) | — | the IDE the ModTemplate wiki assumes, for C# work |

## STS1 prior art worth reading

- **CommunicationMod** (ForgottenArbiter) and **spirecomm**: the STS1 state/action protocol that
  STS2MCP resembles.
- **sts_lightspeed** (gamerpuppy): a fast C++ STS1 simulator with tree search. The closest model
  for `sim/`.
- **bottled_ai** (xaved88): a heuristic STS1 bot with a good scoring design for card picks.
- Index of STS1 bots and simulators: [slaythespire.dev/projects](https://slaythespire.dev/projects/).
