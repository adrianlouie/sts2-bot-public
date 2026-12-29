// EncounterDump: turns encounters and acts into plain dictionaries.
//
// Output shape is the raw-dump contract documented in bot/extract/monsters_encounters.py.
//
// An encounter's lineup comes from GenerateMonsters(), which is protected and may draw from the
// private `_rng`. The game fills `_rng` from the run (EncounterModel.cs:268); here it is set by
// reflection to a seeded Rng, so a lineup is reproducible. Gold rewards read the Ascension, so
// they are dumped at each level through the stub, like monster numbers.
using System.Reflection;
using System.Text.Json;
using MegaCrit.Sts2.Core.Models;
using MegaCrit.Sts2.Core.Random;

namespace ModelDump;

internal static class EncounterDump
{
    /// <summary>How many seeds each lineup is sampled over. Fixed, so the dump is reproducible.</summary>
    public const int LineupSeeds = 32;

    private const BindingFlags Instance = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic;

    private static readonly FieldInfo RngField = typeof(EncounterModel).GetField("_rng", Instance)!;
    private static readonly MethodInfo GenerateMonsters = typeof(EncounterModel).GetMethod("GenerateMonsters", Instance)!;
    private static readonly PropertyInfo WeakCount = typeof(ActModel).GetProperty("NumberOfWeakEncounters", Instance)!;

    /// <summary>One encounter, with gold at each Ascension 0..10 and sampled lineups.</summary>
    public static Dictionary<string, object?> DumpEncounter(EncounterModel encounter, bool inActPool, List<string> notes)
    {
        var levels = new List<Dictionary<string, object?>>();
        try
        {
            for (int level = 0; level <= MonsterDump.MaxAscension; level++)
            {
                AscensionStub.Current = level;
                levels.Add(new Dictionary<string, object?>
                {
                    ["ascension"] = level,
                    ["min_gold"] = encounter.MinGoldReward,   // EncounterModel.cs:64
                    ["max_gold"] = encounter.MaxGoldReward,   // :83
                });
            }
        }
        finally { AscensionStub.Current = 0; }

        Type type = encounter.GetType();
        return new Dictionary<string, object?>
        {
            ["class"] = type.Name,
            ["id"] = encounter.Id.Entry,
            ["in_act_pool"] = inActPool,
            ["room_type"] = encounter.RoomType.ToString(),
            ["is_weak"] = encounter.IsWeak,
            ["tags"] = encounter.Tags.Select(t => t.ToString()).OrderBy(n => n, StringComparer.Ordinal).ToList(),
            ["slots"] = encounter.Slots.ToList(),
            ["possible_monsters"] = Ids(encounter.AllPossibleMonsters.Select(m => m.Id.Entry).Distinct()),
            ["gives_rewards"] = encounter.ShouldGiveRewards,
            ["overrides"] = Dumper.Overrides(type),
            ["consts"] = Dumper.Consts(type),
            ["lineups"] = Lineups(encounter, notes),
            ["levels"] = levels,
        };
    }

    /// <summary>
    /// Distinct lineups over <see cref="LineupSeeds"/> seeded Rngs, as (monster id, slot) lists. If any
    /// seed throws (the encounter needs run or combat state) the result is null: a partial list
    /// would look complete. The id goes into <paramref name="notes"/> for the console summary.
    /// </summary>
    private static List<object?>? Lineups(EncounterModel encounter, List<string> notes)
    {
        var distinct = new SortedDictionary<string, object?>(StringComparer.Ordinal);
        try
        {
            for (uint seed = 0; seed < LineupSeeds; seed++)
            {
                var copy = (EncounterModel)encounter.ToMutable();
                RngField.SetValue(copy, new Rng(seed));
                var generated = (IReadOnlyList<(MonsterModel Monster, string? Slot)>)GenerateMonsters.Invoke(copy, null)!;
                var lineup = generated.Select(m => new object?[] { m.Monster.Id.Entry, m.Slot }).ToList();
                distinct[JsonSerializer.Serialize(lineup)] = new Dictionary<string, object?> { ["monsters"] = lineup };
            }
        }
        catch (Exception e)
        {
            notes.Add($"lineups null for {encounter.Id.Entry}: {Root(e).GetType().Name}: {Root(e).Message}");
            return null;
        }
        return distinct.Values.ToList();
    }

    /// <summary>One act and which encounters it can roll, split the way ActModel splits them.</summary>
    public static Dictionary<string, object?> DumpAct(ActModel act) => new()
    {
        ["class"] = act.GetType().Name,
        ["id"] = act.Id.Entry,
        ["number_of_weak_encounters"] = (int)WeakCount.GetValue(act)!,   // ActModel.cs:132
        ["weak"] = EncounterIds(act.AllWeakEncounters),                  // :149
        ["regular"] = EncounterIds(act.AllRegularEncounters),            // :154
        ["elite"] = EncounterIds(act.AllEliteEncounters),                // :159
        ["boss"] = EncounterIds(act.AllBossEncounters),                  // :164
        ["boss_discovery_order"] = EncounterIds(act.BossDiscoveryOrder), // :195
    };

    private static List<string> EncounterIds(IEnumerable<EncounterModel> encounters) =>
        encounters.Select(e => e.Id.Entry).ToList();

    private static List<string> Ids(IEnumerable<string> ids) => ids.OrderBy(i => i, StringComparer.Ordinal).ToList();

    private static Exception Root(Exception e)
    {
        while (e.InnerException is not null) e = e.InnerException;
        return e;
    }
}
