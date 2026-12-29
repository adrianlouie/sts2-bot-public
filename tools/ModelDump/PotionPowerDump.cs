// PotionPowerDump: turns potions and powers into plain dictionaries.
//
// Output shape is the raw-dump contract documented in bot/extract/potions_powers.py.
//
// Both kinds look like relics: the class's own numbers are in CanonicalVars and its behaviour is in
// hook overrides (OnUse, AfterApplied, ...), which are code and stay out of the data. Only members
// that are plain values on the canonical instance are read. Owner, CombatState, IsVisible, Icon and
// the *Description getters need a run, a combat or the engine, so they are never touched (rules text
// comes from the .pck instead).
using MegaCrit.Sts2.Core.Models;

namespace ModelDump;

internal static class PotionPowerDump
{
    // Members every potion or power overrides just to implement an abstract one, or that restate a
    // dumped field. Left in `overrides` they would be noise on every item.
    private static readonly string[] PotionStatic = { "Rarity", "Usage", "TargetType", "CanBeGeneratedInCombat" };
    private static readonly string[] PowerStatic = { "Type", "StackType", "InstanceType", "AllowNegative", "ShouldScaleInMultiplayer" };

    /// <summary>Static data of one potion. Getters are the ones read safely in PotionModel.cs:103-159.</summary>
    public static Dictionary<string, object?> DumpPotion(PotionModel potion) => new()
    {
        ["class"] = potion.GetType().Name,
        ["id"] = potion.Id.Entry,
        ["pool"] = potion.Pool.Id.Entry,                                    // PotionModel.cs:109
        ["rarity"] = potion.Rarity.ToString(),                              // :103
        ["usage"] = potion.Usage.ToString(),                                // :105
        ["target"] = potion.TargetType.ToString(),                          // :107
        ["can_be_generated_in_combat"] = potion.CanBeGeneratedInCombat,     // :159
        ["vars"] = Dumper.DumpVars(potion.DynamicVars.Values),              // :134
        ["overrides"] = Dumper.Overrides(potion.GetType(), PotionStatic),
        ["consts"] = Dumper.Consts(potion.GetType()),
    };

    /// <summary>
    /// Static data of one power, read from the canonical instance. <c>StackType</c> of
    /// MonologuePower and ShrinkPower reads state (a var, Amount), so those two report the canonical
    /// value; the transform keeps their names in `overrides` via a pinned list in the tests.
    /// </summary>
    public static Dictionary<string, object?> DumpPower(PowerModel power) => new()
    {
        ["class"] = power.GetType().Name,
        ["id"] = power.Id.Entry,
        ["type"] = power.Type.ToString(),                                   // PowerModel.cs:142
        ["stack_type"] = power.StackType.ToString(),                        // :236
        ["instance_type"] = power.InstanceType.ToString(),                  // :144
        ["allow_negative"] = power.AllowNegative,                           // :238
        ["scale_in_multiplayer"] = power.ShouldScaleInMultiplayer,          // :342
        ["vars"] = Dumper.DumpVars(power.DynamicVars.Values),               // :325
        ["overrides"] = PowerOverrides(power),
        ["consts"] = Dumper.Consts(power.GetType()),
    };

    /// <summary>
    /// The power's overrides, plus <c>StackType</c> when its getter is not a bare constant, so the
    /// simulator knows to special-case it. A constant getter compiles to <c>ldc.i4.N; ret</c> (2
    /// bytes); anything longer branches or reads state (MonologuePower.cs reads a var, ShrinkPower.cs
    /// reads Amount through a private property). IlScan does not follow calls, so the size is the
    /// reliable signal.
    /// </summary>
    private static List<string> PowerOverrides(PowerModel power)
    {
        var names = Dumper.Overrides(power.GetType(), PowerStatic);
        var getter = power.GetType().GetProperty("StackType", System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.Public | System.Reflection.BindingFlags.DeclaredOnly)?.GetGetMethod();
        if (getter?.GetMethodBody()?.GetILAsByteArray()?.Length > 2)
        {
            names.Add("StackType");
            names.Sort(StringComparer.Ordinal);
        }
        return names;
    }
}
