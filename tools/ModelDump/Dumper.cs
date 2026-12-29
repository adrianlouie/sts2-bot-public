// Dumper: injects every model into ModelDb and turns cards, relics, potions, powers, events, monsters,
// encounters and acts into plain dictionaries (PotionPowerDump.cs, EventDump.cs, MonsterDump.cs and
// EncounterDump.cs do the last six).
// Reads only an allowlist of members. Enumerating every property kills the process on
// Godot-backed getters (Frame, Portrait, ...), so the only generic reflection is over the
// declaring class's own overrides and const fields, with a UI denylist.
using System.Reflection;
using System.Security.Cryptography;
using System.Text.Json;
using MegaCrit.Sts2.Core.Localization.DynamicVars;
using MegaCrit.Sts2.Core.Models;

namespace ModelDump;

internal static class Dumper
{
    public const string ToolVersion = "6";

    /// <summary>Things worth a line in the console that are not failures (encounters with no lineups).</summary>
    public static readonly List<string> Notes = new();

    /// <summary>Mirrors <c>ModelDb.Init()</c> (ModelDb.cs:389) without the mod manager it needs.</summary>
    public static void InjectAllModels(List<string> failures)
    {
        var assembly = typeof(ModelDb).Assembly;
        foreach (Type type in assembly.GetTypes())
        {
            if (!type.IsClass || type.IsAbstract || !typeof(AbstractModel).IsAssignableFrom(type)) continue;
            if (type.GetConstructor(Type.EmptyTypes) is null) continue;
            try { ModelDb.Inject(type); }
            catch (Exception e) { failures.Add($"inject {type.Name}: {Root(e).Message}"); }
        }
    }

    public static Dictionary<string, object?> Build(string dataDir, List<string> failures)
    {
        LocStub.Apply();
        AscensionStub.Apply();
        // The order of each pool's GenerateAllCards (CardPoolModel.AllCards, :44): combat card
        // generation draws from the pool in this order, which is not id order.
        var poolIndex = new Dictionary<string, int>();
        foreach (CardPoolModel pool in ModelDb.AllCardPools)
        {
            int index = 0;
            foreach (CardModel poolCard in pool.AllCards) poolIndex.TryAdd($"{pool.Id.Entry}/{poolCard.Id.Entry}", index++);
        }
        var cards = new List<Dictionary<string, object?>>();
        foreach (CardModel card in ModelDb.AllCards.OrderBy(c => c.Id.Entry, StringComparer.Ordinal))
        {
            try
            {
                var dumped = DumpCard(card);
                dumped["pool_index"] = poolIndex.TryGetValue($"{card.Pool.Id.Entry}/{card.Id.Entry}", out int at) ? at : null;
                cards.Add(dumped);
            }
            catch (Exception e) { failures.Add($"card {card.Id.Entry}: {Root(e).GetType().Name}: {Root(e).Message}"); }
        }
        var relics = new List<Dictionary<string, object?>>();
        foreach (RelicModel relic in ModelDb.AllRelics.OrderBy(r => r.Id.Entry, StringComparer.Ordinal))
        {
            try { relics.Add(DumpRelic(relic)); }
            catch (Exception e) { failures.Add($"relic {relic.Id.Entry}: {Root(e).GetType().Name}: {Root(e).Message}"); }
        }
        // ModelDb.Monsters only lists what an act can spawn (ModelDb.cs:177). Summons, event and
        // test monsters (Osty, Byrdpip, BigDummy, ...) are injected but not in any act pool, so
        // every concrete MonsterModel is dumped and flagged with in_act_pool.
        var inActPool = ModelDb.Monsters.Select(m => m.Id).ToHashSet();
        var monsters = new List<Dictionary<string, object?>>();
        var monsterTypes = typeof(ModelDb).Assembly.GetTypes()
            .Where(t => t.IsClass && !t.IsAbstract && typeof(MonsterModel).IsAssignableFrom(t) && ModelDb.Contains(t)
                && t.Namespace?.Contains("Mocks") != true && !t.Name.StartsWith("Deprecated", StringComparison.Ordinal))
            .OrderBy(t => t.Name, StringComparer.Ordinal);
        foreach (Type type in monsterTypes)
        {
            var monster = ModelDb.GetById<MonsterModel>(ModelDb.GetId(type));
            try
            {
                var dumped = MonsterDump.DumpMonster(monster);
                dumped["in_act_pool"] = inActPool.Contains(monster.Id);
                monsters.Add(dumped);
            }
            catch (Exception e) { failures.Add($"monster {monster.Id.Entry}: {Root(e).GetType().Name}: {Root(e).Message}"); }
        }
        // Same rule as monsters: ModelDb.AllEncounters lists act encounters only (ModelDb.cs:182),
        // but event encounters (the Mysterious Knight, the Architect, ...) are injected too.
        var encountersInActPool = ModelDb.AllEncounters.Select(e => e.Id).ToHashSet();
        var encounters = new List<Dictionary<string, object?>>();
        var encounterTypes = typeof(ModelDb).Assembly.GetTypes()
            .Where(t => t.IsClass && !t.IsAbstract && typeof(EncounterModel).IsAssignableFrom(t) && ModelDb.Contains(t)
                && t.Namespace?.Contains("Mocks") != true && !t.Name.StartsWith("Deprecated", StringComparison.Ordinal))
            .OrderBy(t => t.Name, StringComparer.Ordinal);
        foreach (Type type in encounterTypes)
        {
            var encounter = ModelDb.GetById<EncounterModel>(ModelDb.GetId(type));
            try { encounters.Add(EncounterDump.DumpEncounter(encounter, encountersInActPool.Contains(encounter.Id), Notes)); }
            catch (Exception e) { failures.Add($"encounter {encounter.Id.Entry}: {Root(e).GetType().Name}: {Root(e).Message}"); }
        }
        // Potions: ModelDb.AllPotions includes the mock pool (ModelDb.cs:229), so mocks are filtered
        // by namespace. DeprecatedPotion stays: the game's own compendium lists it.
        // The order of each pool's GenerateAllPotions (PotionPoolModel.AllPotions): potion generation
        // (PotionFactory.CreateRandomPotions) draws from the pools in this order, not id order.
        var potionIndex = new Dictionary<string, int>();
        foreach (PotionPoolModel pool in ModelDb.AllPotionPools)
        {
            int index = 0;
            foreach (PotionModel poolPotion in pool.AllPotions) potionIndex.TryAdd($"{pool.Id.Entry}/{poolPotion.Id.Entry}", index++);
        }
        var potions = new List<Dictionary<string, object?>>();
        foreach (Type type in ConcreteModelTypes<PotionModel>())
        {
            var potion = ModelDb.GetById<PotionModel>(ModelDb.GetId(type));
            try
            {
                var dumped = PotionPowerDump.DumpPotion(potion);
                dumped["pool_index"] = potionIndex.TryGetValue($"{potion.Pool.Id.Entry}/{potion.Id.Entry}", out int at) ? at : null;
                potions.Add(dumped);
            }
            catch (Exception e) { failures.Add($"potion {potion.Id.Entry}: {Root(e).GetType().Name}: {Root(e).Message}"); }
        }
        var powers = new List<Dictionary<string, object?>>();
        foreach (Type type in ConcreteModelTypes<PowerModel>())
        {
            var power = ModelDb.GetById<PowerModel>(ModelDb.GetId(type));
            try { powers.Add(PotionPowerDump.DumpPower(power)); }
            catch (Exception e) { failures.Add($"power {power.Id.Entry}: {Root(e).GetType().Name}: {Root(e).Message}"); }
        }
        // Enchantments: the game has no list of them but ModelDb.DebugEnchantments (ModelDb.cs:106),
        // which includes the mock; mocks are filtered by namespace. DeprecatedEnchantment stays.
        var enchantments = new List<Dictionary<string, object?>>();
        foreach (Type type in ConcreteModelTypes<EnchantmentModel>())
        {
            var enchantment = ModelDb.GetById<EnchantmentModel>(ModelDb.GetId(type));
            try { enchantments.Add(EnchantmentDump.DumpEnchantment(enchantment)); }
            catch (Exception e) { failures.Add($"enchantment {enchantment.Id.Entry}: {Root(e).GetType().Name}: {Root(e).Message}"); }
        }
        // Events: ModelDb.AllEvents leaves out the ancients and TheArchitect (ModelDb.cs:194), so every
        // concrete injected EventModel is dumped and flagged with in_pool. Deprecated ones stay.
        var pooled = EventDump.PooledIds();
        var events = new List<Dictionary<string, object?>>();
        foreach (Type type in ConcreteModelTypes<EventModel>())
        {
            var ev = ModelDb.GetById<EventModel>(ModelDb.GetId(type));
            try { events.Add(EventDump.DumpEvent(ev, pooled.Contains(ev.Id.Entry))); }
            catch (Exception e) { failures.Add($"event {ev.Id.Entry}: {Root(e).GetType().Name}: {Root(e).Message}"); }
        }
        var acts = new List<Dictionary<string, object?>>();
        foreach (ActModel act in ModelDb.Acts.OrderBy(a => a.Id.Entry, StringComparer.Ordinal))
        {
            try { acts.Add(EncounterDump.DumpAct(act)); }
            catch (Exception e) { failures.Add($"act {act.Id.Entry}: {Root(e).GetType().Name}: {Root(e).Message}"); }
        }
        return new Dictionary<string, object?>
        {
            ["header"] = Header(dataDir),
            ["monsters"] = monsters,
            ["encounters"] = encounters,
            ["acts"] = acts,
            ["cards"] = cards,
            ["relics"] = relics,
            ["potions"] = potions,
            ["powers"] = powers,
            ["enchantments"] = enchantments,
            ["events"] = events,
            ["event_pools"] = EventDump.DumpPools(),
        };
    }

    /// <summary>Every concrete, injected model of kind T outside the Mocks namespaces, ordered by class name.</summary>
    internal static IEnumerable<Type> ConcreteModelTypes<T>() where T : AbstractModel =>
        typeof(ModelDb).Assembly.GetTypes()
            .Where(t => t.IsClass && !t.IsAbstract && typeof(T).IsAssignableFrom(t) && ModelDb.Contains(t)
                && t.Namespace?.Contains("Mocks") != true)
            .OrderBy(t => t.Name, StringComparer.Ordinal);

    private static Dictionary<string, object?> Header(string dataDir)
    {
        string dll = Path.Combine(dataDir, "sts2.dll");
        string releaseInfo = Path.Combine(dataDir, "..", "release_info.json");
        string version = JsonDocument.Parse(File.ReadAllText(releaseInfo)).RootElement.GetProperty("version").GetString()!;
        using var stream = File.OpenRead(dll);
        return new Dictionary<string, object?>
        {
            ["game_version"] = version,
            ["sts2_sha256"] = Convert.ToHexString(SHA256.HashData(stream)).ToLowerInvariant(),
            ["tool_version"] = ToolVersion,
            ["dumped_at"] = DateTime.UtcNow.ToString("yyyy-MM-ddTHH:mm:ssZ"),
        };
    }

    /// <summary>Static data of one card, plus its state after each upgrade.</summary>
    private static Dictionary<string, object?> DumpCard(CardModel card)
    {
        var upgrades = new List<Dictionary<string, object?>>();
        // MaxUpgradeLevel is 0 or 1 today (CardModel.cs:781); the cap guards an unbounded override.
        for (int level = 1; level <= Math.Min(card.MaxUpgradeLevel, 99); level++)
        {
            CardModel upgraded = card.ToMutable();                  // CardModel.cs:1187
            for (int i = 0; i < level; i++) upgraded.UpgradeInternal();   // :2115
            upgrades.Add(new Dictionary<string, object?>
            {
                ["level"] = level,
                // Canonical never changes; GetResolved is the base cost after OnUpgrade's
                // EnergyCost.UpgradeBy (CardEnergyCost.cs:351). UpgradeBy ignores X-cost cards.
                ["energy_cost"] = upgraded.EnergyCost.CostsX ? upgraded.EnergyCost.Canonical : upgraded.EnergyCost.GetResolved(),
                ["star_cost"] = upgraded.BaseStarCost,
                ["keywords"] = Names(upgraded.Keywords),
                ["vars"] = DumpVars(upgraded.DynamicVars.Values),
            });
        }
        return new Dictionary<string, object?>
        {
            ["class"] = card.GetType().Name,
            ["id"] = card.Id.Entry,
            ["pool"] = card.Pool.Id.Entry,                      // CardModel.cs:297
            ["type"] = card.Type.ToString(),                    // :288
            ["rarity"] = card.Rarity.ToString(),                // :290
            ["target"] = card.TargetType.ToString(),            // :496
            ["energy_cost"] = card.EnergyCost.Canonical,        // :378, CardEnergyCost.cs:31
            ["energy_cost_x"] = card.EnergyCost.CostsX,         // CardEnergyCost.cs:38
            ["star_cost"] = card.BaseStarCost,                  // :411 (-1 means none)
            ["star_cost_x"] = card.HasStarCostX,                // :467
            ["keywords"] = Names(card.Keywords),                // :525
            ["tags"] = Names(card.Tags),                        // :533
            ["multiplayer_constraint"] = card.MultiplayerConstraint.ToString(),   // :295
            ["max_upgrade_level"] = card.MaxUpgradeLevel,       // :781
            ["can_be_generated_in_combat"] = card.CanBeGeneratedInCombat,         // :642
            ["can_be_generated_by_modifiers"] = card.CanBeGeneratedByModifiers,   // :648
            ["gains_block"] = card.GainsBlock,                  // :670
            ["orb_evoke_type"] = card.OrbEvokeType.ToString(),  // :658
            ["vars"] = DumpVars(card.DynamicVars.Values),       // :537
            ["upgrades"] = upgrades,
            ["overrides"] = Overrides(card.GetType()),
            ["consts"] = Consts(card.GetType()),
        };
    }

    /// <summary>Static data of one relic. Getters are the ones read safely in RelicModel.cs:172-349.</summary>
    private static Dictionary<string, object?> DumpRelic(RelicModel relic) => new()
    {
        ["class"] = relic.GetType().Name,
        ["id"] = relic.Id.Entry,
        ["pool"] = relic.Pool.Id.Entry,                         // RelicModel.cs:174
        ["rarity"] = relic.Rarity.ToString(),                   // :172
        ["merchant_cost"] = relic.MerchantCost,                 // :304
        ["allowed_in_shops"] = relic.IsAllowedInShops,          // :205
        ["stackable"] = relic.IsStackable,                      // :251
        ["used_up"] = relic.IsUsedUp,                           // :236
        ["show_counter"] = relic.ShowCounter,                   // :347
        ["has_upon_pickup_effect"] = relic.HasUponPickupEffect, // :241
        ["spawns_pets"] = relic.SpawnsPets,                     // :246
        ["adds_pet"] = relic.AddsPet,                           // :284
        ["vars"] = DumpVars(relic.DynamicVars.Values),          // :288
        ["overrides"] = Overrides(relic.GetType()),
        ["consts"] = Consts(relic.GetType()),
    };

    private static List<string> Names<T>(IEnumerable<T> values) =>
        values.Select(v => v!.ToString()!).OrderBy(n => n, StringComparer.Ordinal).ToList();

    // Members that only feed the UI. Overriding them says nothing about the mechanics.
    private static readonly string[] UiNames =
    {
        "Title", "ExtraHoverTips", "HoverTips", "FlashSfx", "ShouldFlashOnPlayer", "VisualCardPool",
        "Frame", "Portrait", "Icon", "BigIcon", "SelectionScreenPrompt", "ExtraRunAssetPaths",
        "AddExtraArgsToDescription", "IconBaseName", "HasBuiltInOverlay", "ShouldGlowGoldInternal",
        "ShouldGlowRedInternal", "AncientTextBg", "OnEnqueuePlayVfx", "DisplayAmount", "ShowCounter",
        // Monster presentation (MonsterModel.cs): sound, animation, skins, bestiary, compendium.
        "GenerateAnimator", "SetupSkins", "DeathSfx", "HurtSfx", "HasHurtSfx", "HasDeathSfx", "AttackSfx",
        "CastSfx", "TakeDamageSfx", "TakeDamageSfxType", "ShouldFadeAfterDeath", "ShouldDisappearFromDoom",
        "HasPhobiaSpineSkin", "GenerateBestiaryMoveList", "ShouldShowMoveInBestiary", "ShouldShowInCompendium",
        "ExtraDeathVfxPadding", "DeathAnimLengthOverride", "HpBarSizeReduction", "CanChangeScale",
        // Encounter presentation (EncounterModel.cs): scene, camera, music, background.
        "HasScene", "GetCameraScaling", "GetCameraOffset", "HasCustomBackground", "CustomBgm",
        "BossNodeSpineResource", "AmbientSfx", "FullyCenterPlayers",
    };

    // Overrides that only restate a field this dump already records (cost, keywords, vars, ...).
    // They are not behaviour. TargetType, Type and IsPlayable stay: they can depend on runtime
    // state (MadScience, Shiv, Clash), which the plain field value cannot show.
    private static readonly string[] StaticDataNames =
    {
        "CanonicalVars", "CanonicalKeywords", "CanonicalTags", "CanonicalStarCost", "HasEnergyCostX",
        "HasStarCostX", "MaxUpgradeLevel", "MultiplayerConstraint", "Rarity", "GainsBlock",
        "OrbEvokeType", "CanBeGeneratedInCombat", "CanBeGeneratedByModifiers", "IsAllowedInShops",
        "IsStackable", "IsUsedUp", "HasUponPickupEffect", "SpawnsPets", "AddsPet", "MerchantCost",
        // Monsters: hp and the move graph are dumped as fields (MonsterDump.cs).
        "MinInitialHp", "MaxInitialHp", "GenerateMoveStateMachine",
        // Encounters: room type, tags, slots, gold and the monster list are dumped as fields.
        "RoomType", "Tags", "Slots", "IsWeak", "AllPossibleMonsters", "ShouldGiveRewards",
        "MinGoldReward", "MaxGoldReward",
    };

    /// <summary>
    /// Virtual members the class itself overrides (methods and property getters), minus the UI
    /// ones and the ones that restate a dumped field. It is a cheap signal for which mechanics an item uses (OnPlay, IsPlayable,
    /// AfterCardDrawn, ...), for the version diff (2.4) and the effect tokens (6.1).
    /// </summary>
    public static List<string> Overrides(Type type, string[]? alsoStatic = null)
    {
        var names = new SortedSet<string>(StringComparer.Ordinal);
        const BindingFlags flags = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly;
        foreach (MethodInfo m in type.GetMethods(flags))
        {
            if (!m.IsVirtual || m.IsFinal && m.GetBaseDefinition() == m) continue;
            MethodInfo baseDef = m.GetBaseDefinition();
            if (baseDef == m || baseDef.DeclaringType == typeof(object)) continue;
            string name = m.Name.StartsWith("get_") ? m.Name[4..] : m.Name;
            if (name.StartsWith('<') || IsUi(name) || alsoStatic?.Contains(name) == true) continue;
            names.Add(name);
        }
        return names.ToList();
    }

    private static bool IsUi(string name) =>
        UiNames.Contains(name) || StaticDataNames.Contains(name) || name.EndsWith("Path") || name.EndsWith("Paths") || name.Contains("Portrait");

    /// <summary>
    /// The class's own numeric const fields, by name (PenNib._attacksThreshold = 10,
    /// TwoTailedRat._callForBackupChance = 0.75). Floats and doubles are kept as decimals so the JSON
    /// is exact; consts that only tune animation or layout are left out (<see cref="IsPresentationConst"/>).
    /// The audit of step 2.5 found the first version dropped every float, losing three gameplay
    /// values: _callForBackupChance, _prismaticOdds and _damageRequirement.
    /// </summary>
    public static Dictionary<string, object?> Consts(Type type)
    {
        var result = new SortedDictionary<string, object?>(StringComparer.Ordinal);
        const BindingFlags flags = BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly;
        foreach (FieldInfo f in type.GetFields(flags))
        {
            if (!f.IsLiteral || f.IsInitOnly) continue;
            object? value = f.GetRawConstantValue();
            switch (value)
            {
                case int or long or decimal:
                    result[f.Name] = value;
                    break;
                case float single when !IsPresentationConst(f.Name):
                    result[f.Name] = (decimal)single;
                    break;
                case double dbl when !IsPresentationConst(f.Name):
                    result[f.Name] = (decimal)dbl;
                    break;
            }
        }
        return new Dictionary<string, object?>(result);
    }

    /// <summary>Whether a const's name says it tunes animation or layout, not a rule (sovereignBladeAnimDelay, _tweenTime, _paddingDistanceFromMonster).</summary>
    private static bool IsPresentationConst(string name)
    {
        string lower = name.ToLowerInvariant();
        return new[] { "anim", "tween", "padding", "delay", "duration", "distance" }.Any(lower.Contains);
    }

    /// <summary>
    /// One entry per DynamicVar. <c>PowerVar&lt;T&gt;</c> is named after T, so T goes in <c>power</c>
    /// (PowerVar.cs:11); a StringVar carries text, not a number (StringVar.cs).
    /// </summary>
    public static List<Dictionary<string, object?>> DumpVars(IEnumerable<DynamicVar> vars)
    {
        var list = new List<Dictionary<string, object?>>();
        foreach (DynamicVar v in vars)
        {
            Type type = v.GetType();
            string kind = type.Name.Split('`')[0];
            list.Add(new Dictionary<string, object?>
            {
                ["name"] = v.Name,
                ["kind"] = kind,
                ["base"] = v.BaseValue,
                ["power"] = type.IsGenericType ? type.GetGenericArguments()[0].Name : null,
                ["text"] = v is StringVar s ? s.StringValue : null,
            });
        }
        return list;
    }

    public static string ToJson(object document) =>
        JsonSerializer.Serialize(document, new JsonSerializerOptions { WriteIndented = true }) + "\n";

    private static Exception Root(Exception e)
    {
        while (e.InnerException is not null) e = e.InnerException;
        return e;
    }
}
