// LocStub: makes LocString.GetFormattedText work without the engine.
//
// Three relics (PaelsClaw, PaelsGrowth, RoyalStamp) build a StringVar in CanonicalVars from
// ModelDb.Enchantment<X>().Title.GetFormattedText(), which needs LocManager (and so Godot).
// The text itself is not wanted here (rules text comes from the .pck, bot/extract/pck.py), so
// the patched method returns "<table>:<key>", which is stable and says where the text lives.
using HarmonyLib;
using MegaCrit.Sts2.Core.Localization;

namespace ModelDump;

internal static class LocStub
{
    public static void Apply()
    {
        var harmony = new Harmony("sts2-bot.modeldump.locstub");
        var target = AccessTools.Method(typeof(LocString), nameof(LocString.GetFormattedText));
        var prefix = new HarmonyMethod(typeof(LocStub), nameof(Prefix));
        harmony.Patch(target, prefix: prefix);
    }

    // Returning false skips the original method and uses __result.
    private static bool Prefix(LocString __instance, ref string __result)
    {
        __result = $"{__instance.LocTable}:{__instance.LocEntryKey}";
        return false;
    }
}
