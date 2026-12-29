// EventDump: turns events, ancients and the act event pools into plain dictionaries.
//
// Output shape is the raw-dump contract documented in bot/extract/events.py.
//
// An event cannot be run offline: its options need an Owner, an Rng and LocManager
// (EventModel.GenerateInitialOptions, EventModel.cs:303), and its outcomes are async code that
// moves between pages (SetEventState, :526). So an event is described, never executed. The pages
// and option texts come from the .pck by key. From the class itself this dump reads, by IL:
//   - which handler method each option key is wired to (a `ldftn` of the method, then the key),
//   - what every handler touches: *Cmd calls and the models it names (generic arguments such as
//     ModelDb.Relic<T>()), following calls into the event's own helper methods,
//   - for an ancient, the relics it can offer (RelicOption<T>() calls),
//   - what IsAllowed(IRunState) reads (a hint, like a monster's branch condition).
// Only members that are plain values on the canonical instance are read directly. Owner, Rng,
// CurrentOptions, GameInfoOptions and AllPossibleOptions are never touched.
using System.Reflection;
using System.Reflection.Emit;
using System.Text.RegularExpressions;
using MegaCrit.Sts2.Core.Models;

namespace ModelDump;

internal static class EventDump
{
    private const BindingFlags AllMembers =
        BindingFlags.Instance | BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly;

    // "AROMA_OF_CHAOS.pages.INITIAL.options.LET_GO": the key an option is built with (EventModel.cs:686).
    // A key that ends in "_" is the front half of one the game builds by concatenation
    // (ColossalFlower), not an option, so it is not matched.
    private static readonly Regex OptionKey = new(@"^[A-Z0-9_]+\.pages\.[A-Z0-9_]+\.options\.[A-Z0-9_]*[A-Z0-9]$", RegexOptions.Compiled);

    // Kinds of model an event can name, in the order they are reported.
    private static readonly (string Kind, Type Base)[] RefKinds =
    {
        ("relics", typeof(RelicModel)),
        ("cards", typeof(CardModel)),
        ("potions", typeof(PotionModel)),
        ("powers", typeof(PowerModel)),
        ("encounters", typeof(EncounterModel)),
        ("enchantments", typeof(EnchantmentModel)),
        ("afflictions", typeof(AfflictionModel)),
    };

    /// <summary>One event or ancient, read from the canonical instance and the class's IL.</summary>
    public static Dictionary<string, object?> DumpEvent(EventModel ev, bool inPool)
    {
        Type type = ev.GetType();
        var declared = DeclaredMethods(type);
        var handlerNames = HandlerNames(type, declared);
        var optionHandlers = PairOptions(type, declared, handlerNames);

        var handlers = new List<Dictionary<string, object?>>();
        foreach (string name in handlerNames.OrderBy(n => n, StringComparer.Ordinal))
        {
            var roots = declared.Where(m => m.Name == name).ToList();
            var touched = Collect(type, roots);
            handlers.Add(new Dictionary<string, object?>
            {
                ["name"] = name,
                ["commands"] = touched.Commands.ToList(),
                ["references"] = RefsDict(touched.Refs),
            });
        }

        // Everything the class touches, including methods no option is wired to: FakeMerchant starts its
        // fight from a method that is not a handler, so per-handler data alone would lose it.
        var whole = Collect(type, declared);

        // An ancient offers relics through RelicOption<T>() calls in AllPossibleOptions and the
        // property getters it reads (Neow.cs:49-110); a handler's own relic references are not offers.
        var offers = new List<string>();
        if (ev is AncientEventModel)
        {
            var roots = declared.Where(m => m.Name is "get_AllPossibleOptions" or "GenerateInitialOptions").ToList();
            offers = Collect(type, roots).Refs["relics"].ToList();
        }

        return new Dictionary<string, object?>
        {
            ["class"] = type.Name,
            ["id"] = ev.Id.Entry,
            ["kind"] = ev is AncientEventModel ? "ancient" : "event",
            ["loc_table"] = ev.LocTable,                                    // EventModel.cs:60
            ["is_shared"] = ev.IsShared,                                    // :81
            ["layout_type"] = ev.LayoutType.ToString(),                     // :164
            ["in_pool"] = inPool,
            ["canonical_encounter"] = ev.CanonicalEncounter?.Id.Entry,      // :89
            ["vars"] = Dumper.DumpVars(ev.DynamicVars.Values),              // :121
            ["overrides"] = Dumper.Overrides(type, EventStatic),
            ["consts"] = Dumper.Consts(type),
            ["is_allowed"] = IsAllowedRef(type),
            ["commands"] = whole.Commands.ToList(),
            ["references"] = RefsDict(whole.Refs),
            ["option_handlers"] = optionHandlers,
            ["handlers"] = handlers,
            ["offers"] = offers,
        };
    }

    // Overrides that restate a dumped field, or that every event has (the abstract GenerateInitialOptions).
    private static readonly string[] EventStatic = { "LocTable", "IsShared", "LayoutType", "CanonicalEncounter", "GenerateInitialOptions" };

    /// <summary>
    /// Where each act's events and ancients come from (ActModel.AllEvents / AllAncients, ActModel.cs:202-208)
    /// and the shared lists (ModelDb.cs:157, :189).
    /// </summary>
    public static Dictionary<string, object?> DumpPools() => new()
    {
        ["acts"] = ModelDb.Acts.OrderBy(a => a.Id.Entry, StringComparer.Ordinal).Select(a => new Dictionary<string, object?>
        {
            ["act"] = a.Id.Entry,
            ["events"] = Ids(a.AllEvents.Select(e => e.Id.Entry)),
            ["ancients"] = Ids(a.AllAncients.Select(e => e.Id.Entry)),
        }).ToList(),
        ["shared_events"] = Ids(ModelDb.AllSharedEvents.Select(e => e.Id.Entry)),
        ["shared_ancients"] = Ids(ModelDb.AllSharedAncients.Select(e => e.Id.Entry)),
    };

    /// <summary>Every event id that some act or shared list holds.</summary>
    public static HashSet<string> PooledIds()
    {
        var ids = new HashSet<string>(StringComparer.Ordinal);
        foreach (var act in ModelDb.Acts)
        {
            ids.UnionWith(act.AllEvents.Select(e => e.Id.Entry));
            ids.UnionWith(act.AllAncients.Select(e => e.Id.Entry));
        }
        ids.UnionWith(ModelDb.AllSharedEvents.Select(e => e.Id.Entry));
        ids.UnionWith(ModelDb.AllSharedAncients.Select(e => e.Id.Entry));
        return ids;
    }

    private static List<string> Ids(IEnumerable<string> ids) => ids.Distinct().OrderBy(i => i, StringComparer.Ordinal).ToList();

    /// <summary>The event's own methods and those of its nested types (async state machines, closures, lambdas).</summary>
    private static List<MethodBase> DeclaredMethods(Type type)
    {
        var list = new List<MethodBase>();
        list.AddRange(type.GetMethods(AllMembers));
        foreach (Type nested in type.GetNestedTypes(BindingFlags.Public | BindingFlags.NonPublic))
        {
            list.AddRange(nested.GetMethods(AllMembers));
            list.AddRange(nested.GetConstructors(AllMembers));
        }
        return list;
    }

    private static bool IsCompilerGenerated(MemberInfo m) =>
        m.Name.StartsWith('<') || m.DeclaringType?.Name.StartsWith('<') == true;

    /// <summary>A member that belongs to <paramref name="type"/> or to a type the compiler nested in it.</summary>
    private static bool IsOwn(MemberInfo m, Type type) => m.DeclaringType == type || m.DeclaringType?.DeclaringType == type;

    /// <summary>
    /// Named methods of the event that are the target of a <c>ldftn</c> anywhere in its IL: the
    /// handlers (<c>new EventOption(this, LetGo, key)</c> compiles to <c>ldftn LetGo</c>). Lambdas are
    /// compiler-generated and not handlers by name; options wired to one report no handler.
    /// </summary>
    private static HashSet<string> HandlerNames(Type type, List<MethodBase> declared)
    {
        var names = new HashSet<string>(StringComparer.Ordinal);
        foreach (MethodBase method in declared)
            foreach (IlItem item in IlScan.Trace(method))
                if (item.Op == OpCodes.Ldftn && item.Member is MethodInfo target && target.DeclaringType == type && !IsCompilerGenerated(target))
                    names.Add(target.Name);
        return names;
    }

    /// <summary>
    /// Pairs each option key with the handler delegate created just before it. A key with no handler
    /// before it (<c>new EventOption(this, null, key)</c>, a locked option) pairs with null. The first
    /// pairing of a key wins.
    /// </summary>
    private static Dictionary<string, string?> PairOptions(Type type, List<MethodBase> declared, HashSet<string> handlers)
    {
        var pairs = new Dictionary<string, string?>(StringComparer.Ordinal);
        foreach (MethodBase method in declared)
        {
            string? pending = null;
            foreach (IlItem item in IlScan.Trace(method))
            {
                if (item.Op == OpCodes.Ldftn && item.Member is MethodInfo target && target.DeclaringType == type && handlers.Contains(target.Name))
                    pending = target.Name;
                else if (item.Text is { } text && OptionKey.IsMatch(text))
                {
                    if (!pairs.ContainsKey(text)) pairs[text] = pending;
                    pending = null;
                }
                else if (item.Member is { } member && (member.DeclaringType?.Name == "EventOption" || member.Name.StartsWith("RelicOption", StringComparison.Ordinal)))
                    pending = null;
            }
        }
        return pairs;
    }

    private sealed record Touched(SortedSet<string> Commands, Dictionary<string, SortedSet<string>> Refs);

    /// <summary>
    /// What <paramref name="roots"/> touch, following calls into the event's own methods and its
    /// lambdas (but not into other handlers: a <c>ldftn</c> of a named method is a wiring, not a call).
    /// </summary>
    private static Touched Collect(Type type, IEnumerable<MethodBase> roots)
    {
        var commands = new SortedSet<string>(StringComparer.Ordinal);
        var refs = RefKinds.ToDictionary(k => k.Kind, _ => new SortedSet<string>(StringComparer.Ordinal));
        var seen = new HashSet<MethodBase>();
        var queue = new Queue<MethodBase>(roots);
        while (queue.Count > 0)
        {
            MethodBase method = queue.Dequeue();
            if (!seen.Add(method)) continue;
            foreach (IlItem item in IlScan.Trace(method))
            {
                if (item.Member is not MethodBase called) continue;
                Type? owner = called.DeclaringType;
                if (owner is not null && owner.Name.EndsWith("Cmd", StringComparison.Ordinal) && !IsCompilerGenerated(called))
                    commands.Add($"{owner.Name}.{called.Name}");
                foreach (Type candidate in Candidates(called))
                    if (Classify(candidate, type) is { } kind && IdOf(candidate) is { } id)
                        refs[kind].Add(id);
                bool follow = IsOwn(called, type) &&
                    (item.Op == OpCodes.Call || item.Op == OpCodes.Callvirt || item.Op == OpCodes.Newobj ||
                     (item.Op == OpCodes.Ldftn && IsCompilerGenerated(called)));
                if (follow) queue.Enqueue(called);
            }
        }
        return new Touched(commands, refs);
    }

    /// <summary>The types a call names: its declaring type and, for a generic method, its type arguments.</summary>
    private static IEnumerable<Type> Candidates(MethodBase called)
    {
        if (called.DeclaringType is { } owner) yield return owner;
        if (called is MethodInfo { IsGenericMethod: true } generic)
            foreach (Type argument in generic.GetGenericArguments())
                yield return argument;
    }

    private static string? Classify(Type candidate, Type eventType)
    {
        if (!candidate.IsClass || candidate.IsAbstract || candidate == eventType) return null;
        if (candidate.Namespace?.Contains("Mocks") == true) return null;
        foreach (var (kind, baseType) in RefKinds)
            if (baseType.IsAssignableFrom(candidate)) return kind;
        return null;
    }

    private static string? IdOf(Type model)
    {
        try { return ModelDb.Contains(model) ? ModelDb.GetId(model).Entry : null; }
        catch (Exception) { return null; }
    }

    private static Dictionary<string, object?> RefsDict(Dictionary<string, SortedSet<string>> refs) =>
        RefKinds.ToDictionary(k => k.Kind, k => (object?)refs[k.Kind].ToList());

    /// <summary>
    /// A hint for <c>IsAllowed(IRunState)</c> (EventModel.cs:324): what it and its lambdas read. It takes
    /// the run state, so it cannot be evaluated here. Null when the event does not override it.
    /// </summary>
    private static Dictionary<string, object?>? IsAllowedRef(Type type)
    {
        MethodInfo? method = type.GetMethod("IsAllowed", AllMembers);
        if (method is null) return null;
        var reads = new SortedSet<string>(StringComparer.Ordinal);
        var numbers = new SortedSet<double>();
        var strings = new SortedSet<string>(StringComparer.Ordinal);
        var parts = new List<MethodBase> { method };
        foreach (Type nested in type.GetNestedTypes(BindingFlags.Public | BindingFlags.NonPublic))
            parts.AddRange(nested.GetMethods(AllMembers).Where(m => m.Name.StartsWith("<IsAllowed>", StringComparison.Ordinal)));
        foreach (MethodBase part in parts)
        {
            var (r, literals) = IlScan.Refs(part);
            reads.UnionWith(r);
            foreach (object literal in literals)
            {
                if (literal is string s) strings.Add(s);
                else numbers.Add(Convert.ToDouble(literal));
            }
        }
        var all = new List<object>();
        all.AddRange(numbers.Select(n => n == Math.Floor(n) && Math.Abs(n) < 1e15 ? (object)(long)n : n));
        all.AddRange(strings);
        return new Dictionary<string, object?> { ["method"] = "IsAllowed", ["reads"] = reads.ToList(), ["literals"] = all };
    }
}
