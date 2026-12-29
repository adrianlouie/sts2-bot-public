// Entry point of RngVectors: calls the game's own RNG code (Rng, MegaRandom via Rng, StringHelper,
// ListExtensions) and writes what it returns as JSON. Sits at the start of the offline data flow
// for the simulator (game DLL -> this tool -> sim/tests/fixtures/<version>/rng_vectors.json ->
// Rust tests), so the sim's shuffles can be checked against the real game (plan step 4.1).
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.Loader;
using System.Text.Json;
using MegaCrit.Sts2.Core.Entities.Rngs;
using MegaCrit.Sts2.Core.Extensions;
using MegaCrit.Sts2.Core.Helpers;
using MegaCrit.Sts2.Core.Random;

namespace RngVectors;

/// <summary>A card stand-in ordered like CardModel.CompareTo: ordinal id, then upgrade level.</summary>
internal sealed record Item(string Id, int Upgrade) : IComparable<Item>
{
    public int CompareTo(Item? other) =>
        other is null ? 1
        : string.CompareOrdinal(Id, other.Id) is var c and not 0 ? c
        : Upgrade.CompareTo(other.Upgrade);
}

/// <summary>
/// A card stand-in whose Tag is ignored by the order, so equal copies are told apart by it and the
/// vectors show where List.Sort leaves ties (CardModel.CompareTo ignores the enchantment, the uid
/// and everything else that tells two copies apart).
/// </summary>
internal sealed class Tied(string id, int upgrade, int tag) : IComparable<Tied>
{
    public string Id { get; } = id;
    public int Upgrade { get; } = upgrade;
    public int Tag { get; } = tag;

    public int CompareTo(Tied? other) =>
        other is null ? 1
        : string.CompareOrdinal(Id, other.Id) is var c and not 0 ? c
        : Upgrade.CompareTo(other.Upgrade);
}

internal static class Program
{
    private static int Main(string[] args)
    {
        string? dataDir = null;
        string? outPath = null;
        string version = "";
        for (int i = 0; i < args.Length - 1; i++)
        {
            if (args[i] == "--data-dir") dataDir = args[i + 1];
            if (args[i] == "--out") outPath = args[i + 1];
            if (args[i] == "--version") version = args[i + 1];
        }
        if (dataDir is null || outPath is null || version == "")
        {
            Console.Error.WriteLine("usage: RngVectors --data-dir <game data dir> --version <vX.Y.Z> --out <file.json>");
            return 2;
        }
        // Resolve the game's DLLs from the game folder (they are referenced, not copied).
        AssemblyLoadContext.Default.Resolving += (context, name) =>
        {
            string candidate = Path.Combine(dataDir, name.Name + ".dll");
            return File.Exists(candidate) ? context.LoadFromAssemblyPath(candidate) : null;
        };
        return Run(version, outPath);
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private static int Run(string version, string outPath)
    {
        var seeds = new (ulong Seed, string Name)[]
        {
            (0UL, "shuffle"),
            (1UL, "shuffle"),
            (ulong.MaxValue, "shuffle"),
            (StringHelper.GetDeterministicHashCode("TEST"), "shuffle"),
            (StringHelper.GetDeterministicHashCode("TEST"), "monster_ai"),
            (123456789012345UL, "combat_card_selection"),
            (1UL, "combat_potion_generation"),
            (123456789012345UL, "combat_potion_generation"),
        };
        string[] hashInputs = { "", "shuffle", "TEST", "monster_ai", "Ünïcode ✓ 日本語", new string('x', 2000) };
        int[] maxes = { 1, 2, 3, 7, 10, 100, 1000, int.MaxValue };

        var doc = new Dictionary<string, object?>
        {
            ["game_version"] = version,
            ["hashes"] = hashInputs.Select(s => new { input = s.Length > 100 ? null : s, length = s.Length, hash = StringHelper.GetDeterministicHashCode(s).ToString() }).ToList(),
            ["snake_case"] = Enum.GetNames<RunRngType>().Select(n => new { input = n, output = StringHelper.SnakeCase(n) }).ToList(),
            ["streams"] = seeds.Select(s =>
            {
                // Each list below is drawn from a fresh Rng so the vectors are independent.
                var ints = maxes.Select(m =>
                {
                    var r = new Rng(s.Seed, s.Name);
                    return new { max = m, values = Enumerable.Range(0, 20).Select(_ => r.NextInt(m)).ToList() };
                }).ToList();
                var ranged = new Rng(s.Seed, s.Name);
                var rangeValues = Enumerable.Range(0, 20).Select(_ => ranged.NextInt(-5, 50)).ToList();
                var bools = new Rng(s.Seed, s.Name);
                var boolValues = Enumerable.Range(0, 20).Select(_ => bools.NextBool()).ToList();
                // NextFloat as raw IEEE bits, so the comparison is exact (PotionFactory.CreateRandomPotions
                // reads it and compares against 0.1f and 0.35f).
                var floats = new Rng(s.Seed, s.Name);
                var floatBits = Enumerable.Range(0, 20).Select(_ => BitConverter.SingleToInt32Bits(floats.NextFloat())).ToList();
                // NextFloat(max) as raw bits: RandomBranchState.GetNextState draws NextFloat(sum of
                // weights), so a monster's move roll depends on it. Weights are not powers of two.
                var floatMaxes = new float[] { 0.5f, 2f, 3f, 2.75f, 10.3f };
                var floatMaxVectors = floatMaxes.Select(m =>
                {
                    var r = new Rng(s.Seed, s.Name);
                    return new { max_bits = BitConverter.SingleToInt32Bits(m), values = Enumerable.Range(0, 20).Select(_ => BitConverter.SingleToInt32Bits(r.NextFloat(m))).ToList() };
                }).ToList();
                return new
                {
                    seed = s.Seed.ToString(),
                    name = s.Name,
                    stream_seed = (s.Seed + StringHelper.GetDeterministicHashCode(s.Name)).ToString(),
                    next_int = ints,
                    next_int_range_minus5_50 = rangeValues,
                    next_bool = boolValues,
                    next_float_bits = floatBits,
                    next_float_max = floatMaxVectors,
                };
            }).ToList(),
            ["serialized"] = BuildSerialized(),
            ["shuffles"] = BuildShuffles(),
            ["tied_shuffles"] = BuildTiedShuffles(),
            ["unique_hp"] = BuildUniqueHp(),
        };
        Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(outPath))!);
        File.WriteAllText(outPath, JsonSerializer.Serialize(doc, new JsonSerializerOptions { WriteIndented = true }) + "\n");
        Console.WriteLine($"wrote {outPath}");
        return 0;
    }

    /// <summary>
    /// A stream advanced by a mix of draws, then serialized the way the mod's combat snapshot does
    /// (Rng.ToSerializable: counter plus the four xoshiro words), with what it draws next. The sim
    /// loads the words (plan step 4.5a) and must continue identically, counter included.
    /// </summary>
    private static List<object> BuildSerialized()
    {
        var cases = new (ulong Seed, string Name, int Ints, int Bools, int Doubles)[]
        {
            (1UL, "shuffle", 0, 0, 0),
            (1UL, "monster_ai", 7, 3, 2),
            (123456789012345UL, "niche", 1, 0, 5),
            (ulong.MaxValue, "combat_card_generation", 40, 9, 0),
        };
        return cases.Select(c =>
        {
            var r = new Rng(c.Seed, c.Name);
            for (int i = 0; i < c.Ints; i++) r.NextInt(100);
            for (int i = 0; i < c.Bools; i++) r.NextBool();
            for (int i = 0; i < c.Doubles; i++) r.NextDouble();
            var ser = r.ToSerializable();
            var after = new Rng(ser);
            return (object)new
            {
                seed = c.Seed.ToString(),
                name = c.Name,
                ints = c.Ints,
                bools = c.Bools,
                doubles = c.Doubles,
                counter = ser.counter,
                state = new[] { ser.state0.ToString(), ser.state1.ToString(), ser.state2.ToString(), ser.state3.ToString() },
                next_int_100 = Enumerable.Range(0, 10).Select(_ => after.NextInt(100)).ToList(),
                counter_after = after.ToSerializable().counter,
            };
        }).ToList();
    }

    /// <summary>
    /// The HP roll of Creature.SetUniqueMonsterHpValue (Creature.cs:375-385), line for line: the set
    /// is the range minus the other creatures' max HPs, and NextItem takes the element at a random
    /// index of the set's enumeration order. Nothing is added after a removal, so that order is
    /// ascending; the vectors pin it.
    /// </summary>
    private static List<object> BuildUniqueHp()
    {
        var cases = new (int Min, int Max, int[] Others)[]
        {
            (42, 46, Array.Empty<int>()),
            (42, 46, new[] { 44 }),
            (42, 46, new[] { 42, 43, 44, 45 }),
            (42, 46, new[] { 42, 43, 44, 45, 46 }),
            (11, 17, new[] { 11, 12, 15 }),
            (20, 20, Array.Empty<int>()),
            (20, 20, new[] { 20 }),
        };
        var results = new List<object>();
        foreach (var (seed, name) in new[] { (7UL, "niche"), (StringHelper.GetDeterministicHashCode("TEST"), "niche") })
        {
            foreach (var (min, max, others) in cases)
            {
                var rng = new Rng(seed, name);
                int num = max + 1;
                HashSet<int> set = Enumerable.Range(min, num - min).ToHashSet();
                set.ExceptWith(others);
                var picks = new List<int>();
                for (int i = 0; i < 6; i++)
                {
                    picks.Add(set.Count <= 0 ? rng.NextInt(min, num) : rng.NextItem(set));
                }
                results.Add(new { seed = seed.ToString(), name, min, max, others, picks });
            }
        }
        return results;
    }

    private static List<object> BuildShuffles()
    {
        var starter = new List<string>();
        for (int i = 0; i < 5; i++) starter.Add("CARD.STRIKE_IRONCLAD");
        for (int i = 0; i < 4; i++) starter.Add("CARD.DEFEND_IRONCLAD");
        starter.Add("CARD.BASH");
        // Mixed ids and upgrade levels, to exercise the sort in StableShuffle.
        var mixed = new List<Item>
        {
            new("CARD.BASH", 1), new("CARD.STRIKE_IRONCLAD", 0), new("CARD.ANGER", 0), new("CARD.BASH", 0),
            new("CARD.DEFEND_IRONCLAD", 1), new("CARD.ANGER", 1), new("CARD.ZZZ", 0), new("CARD.STRIKE_IRONCLAD", 1),
        };
        var results = new List<object>();
        foreach (var (seed, name) in new[] { (7UL, "shuffle"), (StringHelper.GetDeterministicHashCode("TEST"), "shuffle") })
        {
            var u = starter.ToList().UnstableShuffle(new Rng(seed, name));
            var sIn = mixed.ToList();
            var s = sIn.StableShuffle(new Rng(seed, name));
            results.Add(new
            {
                seed = seed.ToString(),
                name,
                unstable_input = starter,
                unstable_output = u,
                stable_input = mixed.Select(m => new { m.Id, m.Upgrade }).ToList(),
                stable_output = s.Select(m => new { m.Id, m.Upgrade }).ToList(),
            });
        }
        return results;
    }

    /// <summary>
    /// Piles of 12 to 40 cards with many equal copies, tagged by their input position. `sorted_tags` is
    /// List.Sort alone (insertion sort up to 16 items, introsort above: the order of tied copies is
    /// what the sim must reproduce), `shuffled_tags` is StableShuffle on a stream (plan step 4.5c2).
    /// </summary>
    private static List<object> BuildTiedShuffles()
    {
        var ids = new[] { "CARD.STRIKE_IRONCLAD", "CARD.DEFEND_IRONCLAD", "CARD.BASH", "CARD.ANGER", "CARD.SLIMED" };
        var results = new List<object>();
        foreach (int size in new[] { 1, 2, 3, 12, 16, 17, 24, 40, 60 })
        {
            foreach (ulong seed in new[] { 7UL, 12345UL })
            {
                // A fixed mixed order, so equal copies are scattered, with a few upgraded ones.
                List<Tied> Input() => Enumerable.Range(0, size)
                    .Select(i => (i * 7 + 3) % size)
                    .Select(pos => new Tied(ids[(pos * 3 + pos / 5) % ids.Length], pos % 9 == 0 ? 1 : 0, pos))
                    .ToList();
                var sorted = Input();
                sorted.Sort();
                var shuffled = Input().StableShuffle(new Rng(seed, "shuffle"));
                results.Add(new
                {
                    seed = seed.ToString(),
                    name = "shuffle",
                    input = Input().Select(t => new { t.Id, t.Upgrade, t.Tag }).ToList(),
                    sorted_tags = sorted.Select(t => t.Tag).ToList(),
                    shuffled_tags = shuffled.Select(t => t.Tag).ToList(),
                });
            }
        }
        return results;
    }
}
