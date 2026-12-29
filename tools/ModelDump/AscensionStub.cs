// AscensionStub: lets the dump read a monster's numbers at any Ascension without a run.
//
// Monster HP and move numbers go through AscensionHelper.GetValueIfAscension(level, hard, normal)
// and AscensionHelper.HasAscension, which read RunManager.Instance (AscensionHelper.cs). There is no
// run here, so these prefixes answer from `Current` instead: an Ascension level is active when it
// is at or below the level being dumped (the game's own rule: levels stack).
using HarmonyLib;
using MegaCrit.Sts2.Core.Entities.Ascension;
using MegaCrit.Sts2.Core.Helpers;

namespace ModelDump;

internal static class AscensionStub
{
    /// <summary>The Ascension level (0 to 10) the next reads should see.</summary>
    public static int Current { get; set; }

    public static void Apply()
    {
        var harmony = new Harmony("sts2-bot.modeldump.ascensionstub");
        foreach (var method in typeof(AscensionHelper).GetMethods())
        {
            if (method.Name == nameof(AscensionHelper.GetValueIfAscension) && method.GetParameters().Length == 3)
            {
                string prefix = method.ReturnType == typeof(int) ? nameof(PrefixInt)
                    : method.ReturnType == typeof(float) ? nameof(PrefixFloat)
                    : nameof(PrefixDecimal);
                harmony.Patch(method, prefix: new HarmonyMethod(typeof(AscensionStub), prefix));
            }
        }
        harmony.Patch(
            AccessTools.Method(typeof(AscensionHelper), nameof(AscensionHelper.HasAscension)),
            prefix: new HarmonyMethod(typeof(AscensionStub), nameof(PrefixHas)));
    }

    private static bool Active(AscensionLevel level) => (int)level <= Current;

    private static bool PrefixInt(AscensionLevel level, int ascensionValue, int fallbackValue, ref int __result)
    {
        __result = Active(level) ? ascensionValue : fallbackValue;
        return false;
    }

    private static bool PrefixFloat(AscensionLevel level, float ascensionValue, float fallbackValue, ref float __result)
    {
        __result = Active(level) ? ascensionValue : fallbackValue;
        return false;
    }

    private static bool PrefixDecimal(AscensionLevel level, decimal ascensionValue, decimal fallbackValue, ref decimal __result)
    {
        __result = Active(level) ? ascensionValue : fallbackValue;
        return false;
    }

    private static bool PrefixHas(AscensionLevel level, ref bool __result)
    {
        __result = Active(level);
        return false;
    }
}
