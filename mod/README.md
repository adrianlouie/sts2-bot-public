# mod/: our fork of the STS2MCP bridge mod

Sits at the live end of the data flow (game -> **this mod's REST API** -> `bot/bridge/`). It is a
fork of [STS2MCP](https://github.com/Gennadiyev/STS2MCP) (MIT, copyright Yikun Ji; see `LICENSE`),
taken at upstream commit `55e0648` (v0.4.0 plus the v0.107 fix). Credit is also in `docs/CREDITS.md`.

## Why a fork
Game v0.111.1 removed and renamed lobby types, so upstream 0.4.0 failed to load
(`TypeLoadException: MegaCrit.Sts2.Core.Entities.Multiplayer.LobbyPlayer`) and the bridge never
started. Upstream had no fix, so we carry our own. The REST API is unchanged.

## Changes from upstream
- `McpMod.StateBuilder.cs`: `LoadRunLobby.ConnectedPlayerIds` is now `PlayerIds`
  (`LoadRunLobby.cs:65`); `StartRunLobby.MaxPlayers` became the private `_maxPlayers`
  (`StartRunLobby.cs:76`), read by reflection in `ReadMaxPlayers`.

## Changes since the fork (step 3.4)
- **Shop `busy` and `inventory_open`** in the shop state, and `proceed` clicks the inventory's own
  back button and says why it fails. Lord's Parasol buys the whole stock with the inventory's input
  blocked (`LordsParasol.PurchaseEverything`); `proceed` cannot work until it ends. `busy` reads
  the private `NMerchantInventory._isInputBlocked` by reflection: if a patch renames it, `busy`
  reads false (the old behaviour), so check this field after a game update.
- **Enchant previews** (`%EnchantSinglePreviewContainer`, `%EnchantMultiPreviewContainer`) count as
  selection previews, so `preview_showing`, `confirm_selection` and `cancel_selection` see them
  (`SelectionPreviewContainerNames`). Before, a Kifuda enchant screen could not be confirmed.

## Build and install
```bash
cd mod
DOTNET_ROLL_FORWARD=Major dotnet build STS2_MCP.csproj -c Release \
  -p:STS2GameDir="$HOME/Library/Application Support/Steam/steamapps/common/Slay the Spire 2" -o out
cp out/STS2_MCP.dll "<game>/SlayTheSpire2.app/Contents/MacOS/mods/"
```
`mod_manifest.json` is installed as `mods/STS2_MCP.json`. The game's DLLs stay out of git, so CI
does not build this. Restart the game after installing: mods load only at startup.
