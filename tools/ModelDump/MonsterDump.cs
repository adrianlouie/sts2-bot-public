// MonsterDump: turns each monster into a plain dictionary, once per Ascension level.
//
// Output shape is the raw-dump contract documented in bot/extract/monsters_encounters.py.
//
// The move graph is built by calling the protected GenerateMoveStateMachine() by reflection, as
// MonsterModel.GetIntents() already does for the bestiary (MonsterModel.cs:296). Building it only
// captures the lambdas; it never runs them. The few values we do evaluate (intent damage, constant
// weights) are guarded: anything that could read combat state is reported, not evaluated.
using System.Reflection;
using System.Text.RegularExpressions;
using MegaCrit.Sts2.Core.Models;
using MegaCrit.Sts2.Core.MonsterMoves;
using MegaCrit.Sts2.Core.MonsterMoves.Intents;
using MegaCrit.Sts2.Core.MonsterMoves.MonsterMoveStateMachine;

namespace ModelDump;

internal static partial class MonsterDump
{
    public const int MaxAscension = 10; // AscensionLevel.DoubleBoss

    private const BindingFlags Instance = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic;

    private static readonly MethodInfo Generate =
        typeof(MonsterModel).GetMethod("GenerateMoveStateMachine", Instance)!;
    private static readonly FieldInfo InitialState =
        typeof(MonsterMoveStateMachine).GetField("_initialState", Instance)!;
    private static readonly FieldInfo OnPerform = typeof(MoveState).GetField("_onPerform", Instance)!;
    private static readonly PropertyInfo ConditionalStates =
        typeof(ConditionalBranchState).GetProperty("States", Instance)!;
    private static readonly FieldInfo? RepeatCalc = typeof(MultiAttackIntent).GetField("_repeatCalc", Instance);

    // Anything a lambda reads that ties it to a live fight: its value cannot be trusted at build time.
    [GeneratedRegex("Creature|CombatState|RunState|Player|Rng")]
    private static partial Regex LiveState();

    /// <summary>One entry per Ascension level 0..10; the Python side collapses equal neighbours.</summary>
    public static Dictionary<string, object?> DumpMonster(MonsterModel monster)
    {
        var levels = new List<Dictionary<string, object?>>();
        try
        {
            for (int level = 0; level <= MaxAscension; level++)
            {
                AscensionStub.Current = level;
                levels.Add(DumpLevel(monster, level));
            }
        }
        finally { AscensionStub.Current = 0; }
        Type type = monster.GetType();
        return new Dictionary<string, object?>
        {
            ["class"] = type.Name,
            ["id"] = monster.Id.Entry,
            ["name_key"] = NameKey(monster),
            ["overrides"] = Dumper.Overrides(type),
            ["consts"] = Dumper.Consts(type),
            ["levels"] = levels,
        };
    }

    /// <summary>
    /// The loc key of the display name. It is "&lt;ID&gt;.name" unless a class overrides <c>Title</c>:
    /// the three Decimillipede segments share their abstract base's key (DecimillipedeSegment.cs:49).
    /// Reading <c>Title</c> itself crashes without the engine, so the key is the string literal in
    /// the override's IL. An override built from <c>Id</c> or <c>base.Title</c> keeps the default key;
    /// one with no literal either fails the dump rather than guessing.
    /// </summary>
    private static string NameKey(MonsterModel monster)
    {
        for (Type? t = monster.GetType(); t is not null && t != typeof(MonsterModel); t = t.BaseType)
        {
            MethodInfo? getter = t.GetProperty("Title", Instance | BindingFlags.DeclaredOnly)?.GetMethod;
            if (getter is null) continue;
            var (reads, literals) = IlScan.Refs(getter);
            // A title built from Id (ToughEgg: Id + ".name", or "HATCHLING.name" once hatched) or
            // from base.Title (TestSubject adds variables) keeps the default key of the canonical
            // model. Only a title with neither carries its key as a whole literal.
            if (reads.Any(r => r.EndsWith(".get_Id", StringComparison.Ordinal) || r == "MonsterModel.get_Title")) continue;
            string? key = literals.OfType<string>().FirstOrDefault(l => l.Length > ".name".Length && l.EndsWith(".name", StringComparison.Ordinal));
            return key ?? throw new NotSupportedException($"{t.Name} overrides Title without a literal .name key");
        }
        return monster.Id.Entry + ".name";
    }

    private static Dictionary<string, object?> DumpLevel(MonsterModel monster, int level)
    {
        var machine = (MonsterMoveStateMachine)Generate.Invoke(monster.ToMutable(), null)!;
        return new Dictionary<string, object?>
        {
            ["ascension"] = level,
            ["min_hp"] = monster.MinInitialHp,
            ["max_hp"] = monster.MaxInitialHp,
            ["numbers"] = Numbers(monster),
            ["graph"] = DumpGraph(machine),
        };
    }

    /// <summary>
    /// The class's own int/decimal/float/double properties, static or not (ButtDamage, SliceBlock): the numbers
    /// the move code uses, read through the Ascension stub. Overrides of MonsterModel members are
    /// skipped (MinInitialHp is dumped as hp; the rest is UI), and so is any property that needs a
    /// live Creature (it throws on a canonical model).
    /// </summary>
    private static SortedDictionary<string, object?> Numbers(MonsterModel monster)
    {
        var numbers = new SortedDictionary<string, object?>(StringComparer.Ordinal);
        // Static too: Byrdonis keeps PeckDamage and PeckRepeat as private static properties.
        const BindingFlags flags = Instance | BindingFlags.Static | BindingFlags.DeclaredOnly;
        foreach (PropertyInfo p in monster.GetType().GetProperties(flags))
        {
            MethodInfo? getter = p.GetMethod;
            if (getter is null || p.GetIndexParameters().Length > 0) continue;
            if (getter.IsVirtual && getter.GetBaseDefinition().DeclaringType != getter.DeclaringType) continue;
            if (p.PropertyType != typeof(int) && p.PropertyType != typeof(decimal)
                && p.PropertyType != typeof(float) && p.PropertyType != typeof(double)) continue;
            try { numbers[p.Name] = p.GetValue(getter.IsStatic ? null : monster); }
            catch (Exception) { /* needs a Creature: not a plain number */ }
        }
        return numbers;
    }

    private static Dictionary<string, object?> DumpGraph(MonsterMoveStateMachine machine)
    {
        var initial = (MonsterState)InitialState.GetValue(machine)!;
        var all = machine.States.Values.ToList();
        // Myte builds its INIT_MOVE branch and passes it as the initial state without adding it to
        // the state list; the game still starts there (MonsterMoveStateMachine's constructor keeps
        // _initialState apart from States). Dropping it would lose the opening move's rule.
        if (!machine.States.ContainsKey(initial.Id)) all.Add(initial);
        var states = new List<Dictionary<string, object?>>();
        foreach (MonsterState state in all.OrderBy(s => s.Id, StringComparer.Ordinal))
        {
            states.Add(state switch
            {
                MoveState move => DumpMove(state.Id, move),
                RandomBranchState random => DumpRandom(state.Id, random),
                ConditionalBranchState conditional => DumpConditional(state.Id, conditional),
                // A patch that adds a state type must fail loudly, not be dropped.
                _ => throw new NotSupportedException($"unknown state type {state.GetType().Name} ({state.Id})"),
            });
        }
        return new Dictionary<string, object?> { ["initial"] = initial.Id, ["states"] = states };
    }

    private static Dictionary<string, object?> DumpMove(string id, MoveState move)
    {
        var perform = (Delegate?)OnPerform.GetValue(move);
        return new Dictionary<string, object?>
        {
            ["kind"] = "move",
            ["id"] = id,
            ["follow_up"] = move.FollowUpState?.Id ?? move.FollowUpStateId,
            ["must_perform_once"] = move.MustPerformOnceBeforeTransitioning,
            ["effect"] = perform is null ? null : LambdaRef(perform),
            ["intents"] = move.Intents.Select(DumpIntent).ToList(),
        };
    }

    private static Dictionary<string, object?> DumpRandom(string id, RandomBranchState random)
    {
        var branches = new List<Dictionary<string, object?>>();
        foreach (var branch in random.States)
        {
            // A weight is evaluated only when its lambda reads nothing but its own closure's
            // fields (`() => 1f`); otherwise it may depend on combat state and stays a LambdaRef.
            bool constant = branch.weightLambda is not null
                && IlScan.Refs(branch.weightLambda.Method).Reads.All(r => r.StartsWith("<>c", StringComparison.Ordinal));
            branches.Add(new Dictionary<string, object?>
            {
                ["to"] = branch.stateId,
                ["weight"] = constant ? branch.weightLambda!() : null,
                ["weight_lambda"] = !constant && branch.weightLambda is not null ? LambdaRef(branch.weightLambda) : null,
                ["repeat"] = branch.repeatType.ToString(),
                ["max_times"] = branch.repeatType == MoveRepeatType.CanRepeatXTimes ? branch.maxTimes : null,
                ["cooldown"] = branch.cooldown,
            });
        }
        return new Dictionary<string, object?> { ["kind"] = "random", ["id"] = id, ["branches"] = branches };
    }

    private static Dictionary<string, object?> DumpConditional(string id, ConditionalBranchState conditional)
    {
        var branches = new List<Dictionary<string, object?>>();
        foreach (object? entry in (System.Collections.IEnumerable)ConditionalStates.GetValue(conditional)!)
        {
            Type type = entry!.GetType();
            var condition = (Delegate?)type.GetField("_conditionalLambda", Instance)!.GetValue(entry);
            branches.Add(new Dictionary<string, object?>
            {
                ["to"] = (string)type.GetField("id", Instance)!.GetValue(entry)!,
                ["condition"] = condition is null ? null : LambdaRef(condition),
            });
        }
        return new Dictionary<string, object?> { ["kind"] = "conditional", ["id"] = id, ["branches"] = branches };
    }

    private static Dictionary<string, object?> LambdaRef(Delegate lambda)
    {
        var (reads, literals) = IlScan.Refs(lambda.Method);
        return new Dictionary<string, object?>
        {
            ["method"] = lambda.Method.Name,
            ["reads"] = reads,
            ["literals"] = literals,
        };
    }

    /// <summary>
    /// One intent. Damage and repeats come from the intent's own lambdas, evaluated only when they do
    /// not read live combat state; otherwise the field is null and named in <c>computed</c>.
    /// </summary>
    private static Dictionary<string, object?> DumpIntent(AbstractIntent intent)
    {
        var computed = new List<string>();
        int? damage = null, repeats = null, cardCount = null;
        if (intent is AttackIntent attack)
        {
            damage = Evaluate(attack.DamageCalc, "damage", computed);
            var repeatCalc = intent is MultiAttackIntent ? (Delegate?)RepeatCalc?.GetValue(intent) : null;
            repeats = repeatCalc is null && intent is not MultiAttackIntent
                ? attack.Repeats
                : EvaluateRepeats(intent, repeatCalc, computed);
        }
        if (intent is StatusIntent status) cardCount = status.CardCount;
        return new Dictionary<string, object?>
        {
            ["type"] = intent.IntentType.ToString(),
            ["class_name"] = intent.GetType().Name,
            ["damage"] = damage,
            ["repeats"] = repeats,
            ["card_count"] = cardCount,
            ["computed"] = computed,
        };
    }

    private static int? EvaluateRepeats(AbstractIntent intent, Delegate? repeatCalc, List<string> computed)
    {
        if (repeatCalc is not null && LiveState().IsMatch(string.Join(' ', IlScan.Refs(repeatCalc.Method).Reads)))
        {
            computed.Add("repeats");
            return null;
        }
        try { return ((AttackIntent)intent).Repeats; }
        catch (Exception) { computed.Add("repeats"); return null; }
    }

    private static int? Evaluate(Func<decimal>? calc, string field, List<string> computed)
    {
        if (calc is null || LiveState().IsMatch(string.Join(' ', IlScan.Refs(calc.Method).Reads)))
        {
            computed.Add(field);
            return null;
        }
        try
        {
            decimal value = calc();
            if (value == decimal.Truncate(value)) return (int)value;
        }
        catch (Exception) { /* falls through to computed */ }
        computed.Add(field);
        return null;
    }
}
