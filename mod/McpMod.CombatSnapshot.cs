// Combat snapshot for the simulator's differential test (plan step 4.5a).
//
// Sits in the bridge mod (game -> bridge): a Harmony prefix on CombatManager.SetUpCombat captures,
// before PopulateCombatState shuffles the deck, everything the sim needs to replay the fight
// exactly and that the normal state does not show: the run RNG streams, the deck in order, the
// relics and the monsters with their HP. GET /api/v1/combat_snapshot returns the last one.
// Harmony patch only; no game file is edited.

using System;
using System.Collections.Generic;
using System.Linq;
using System.Reflection;
using System.Text.Json;
using Godot;
using HarmonyLib;
using MegaCrit.Sts2.Core.Combat;
using MegaCrit.Sts2.Core.Entities.Creatures;
using MegaCrit.Sts2.Core.Entities.Players;
using MegaCrit.Sts2.Core.Runs;

namespace STS2_MCP;

public static partial class McpMod
{
    private static string? _combatSnapshotJson;
    private static int _combatSeq;

    /// <summary>The last snapshot as JSON, or null if no fight has started since the game did.</summary>
    internal static string? LastCombatSnapshotJson => _combatSnapshotJson;

    /// <summary>The number of the fight in progress (counts up from 1); 0 before the first.</summary>
    internal static int CombatSeq => _combatSeq;

    /// <summary>
    /// Takes the snapshot. <c>SetUpCombat</c> (CombatManager.cs) calls
    /// <c>Player.PopulateCombatState</c> with the run's shuffle stream, so a prefix sees the streams
    /// exactly as the shuffle will use them, and the monsters after <c>CreateCombatState</c> rolled
    /// their HP on the niche stream.
    /// </summary>
    [HarmonyPatch(typeof(CombatManager), nameof(CombatManager.SetUpCombat))]
    internal static class CombatSnapshotPatch
    {
        [HarmonyPrefix]
        private static void Prefix(CombatState state)
        {
            try
            {
                _combatSeq++;
                _combatSnapshotJson = JsonSerializer.Serialize(BuildCombatSnapshot(state, _combatSeq));
            }
            catch (Exception ex)
            {
                // A failed snapshot must never stop the fight; the recorder sees null and skips it.
                _combatSnapshotJson = null;
                GD.PrintErr($"[STS2 MCP] combat snapshot failed: {ex}");
            }
        }
    }

    private static Dictionary<string, object?> BuildCombatSnapshot(CombatState state, int seq)
    {
        var runState = state.RunState;
        var player = state.Players.First();
        var rngSet = runState.Rng.ToSerializable();

        // Streams by the name the game derives them from (RunRngSet.CreateRng: snake_case of the
        // RunRngType), each as the xoshiro state plus the draw counter (SerializableRng).
        var rngs = new Dictionary<string, object?>();
        foreach (var (type, rng) in rngSet.Rngs)
        {
            rngs[MegaCrit.Sts2.Core.Helpers.StringHelper.SnakeCase(type.ToString())] = new Dictionary<string, object?>
            {
                ["counter"] = rng.counter,
                ["state"] = new[]
                {
                    rng.state0.ToString(), rng.state1.ToString(), rng.state2.ToString(), rng.state3.ToString()
                }
            };
        }

        var deck = new List<Dictionary<string, object?>>();
        foreach (var card in player.Deck.Cards)
        {
            deck.Add(new Dictionary<string, object?>
            {
                ["id"] = card.Id.Entry,
                ["upgrade"] = card.CurrentUpgradeLevel,
                ["enchantment"] = card.Enchantment?.Id.Entry,
                ["enchantment_amount"] = card.Enchantment?.Amount
            });
        }

        var relics = new List<Dictionary<string, object?>>();
        foreach (var relic in player.Relics)
        {
            relics.Add(new Dictionary<string, object?>
            {
                ["id"] = relic.Id.Entry,
                ["counter"] = relic.ShowCounter ? relic.DisplayAmount : null
            });
        }

        var potions = player.Potions.Select(p => p.Id.Entry).ToList();

        var monsters = new List<Dictionary<string, object?>>();
        foreach (var creature in state.Enemies)
        {
            var monster = creature.Monster;
            monsters.Add(new Dictionary<string, object?>
            {
                ["id"] = monster?.Id.Entry,
                ["combat_id"] = creature.CombatId,
                ["slot_name"] = creature.SlotName,
                ["hp"] = creature.CurrentHp,
                ["max_hp"] = creature.MaxHp,
                // The properties an encounter sets before the fight (IsFront, IsAlone,
                // StarterMoveIdx ...): the replay keeps those the monster's program declares.
                ["properties"] = ReadScalarProperties(monster)
            });
        }

        return new Dictionary<string, object?>
        {
            ["combat_seq"] = seq,
            ["game_version"] = ReadGameVersion(),
            ["run_seed"] = runState.Rng.StringSeed,
            ["ascension"] = runState.AscensionLevel,
            ["encounter_id"] = state.Encounter?.Id.Entry,
            ["room_type"] = state.Encounter?.RoomType.ToString(),
            ["rngs"] = rngs,
            ["player"] = new Dictionary<string, object?>
            {
                ["character"] = player.Character.Id.Entry,
                ["hp"] = player.Creature.CurrentHp,
                ["max_hp"] = player.Creature.MaxHp,
                ["gold"] = player.Gold,
                ["max_potion_slots"] = player.MaxPotionCount,
                ["potions"] = potions
            },
            ["deck"] = deck,
            ["relics"] = relics,
            ["monsters"] = monsters
        };
    }

    /// <summary>Public bool and int properties of a model, by name, for the encounter's settings.</summary>
    private static Dictionary<string, object?> ReadScalarProperties(object? model)
    {
        var result = new Dictionary<string, object?>();
        if (model == null) return result;
        foreach (var prop in model.GetType().GetProperties(BindingFlags.Public | BindingFlags.Instance))
        {
            if (prop.GetIndexParameters().Length != 0 || !prop.CanRead) continue;
            if (prop.PropertyType != typeof(bool) && prop.PropertyType != typeof(int)) continue;
            try { result[prop.Name] = prop.GetValue(model); }
            catch { /* a getter that needs live combat state is simply not recorded */ }
        }
        return result;
    }

    private static string? ReadGameVersion()
    {
        try
        {
            var path = System.IO.Path.Combine(
                System.IO.Path.GetDirectoryName(OS.GetExecutablePath()) ?? "", "..", "Resources", "release_info.json");
            using var doc = JsonDocument.Parse(System.IO.File.ReadAllText(path));
            return doc.RootElement.TryGetProperty("version", out var v) ? v.GetString() : null;
        }
        catch { return null; }
    }
}
