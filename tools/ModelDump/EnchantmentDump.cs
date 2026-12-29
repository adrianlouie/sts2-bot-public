// EnchantmentDump: turns enchantments into plain dictionaries.
//
// Output shape is the raw-dump contract documented in bot/extract/enchantments.py.
//
// An enchantment looks like a power or a relic: its numbers are in CanonicalVars and consts, and its
// behaviour is in hook overrides (EnchantDamageAdditive, OnPlay, AfterCardPlayed, ...), which are code
// and stay out of the data. Only members that are plain values on the canonical instance are read:
// Card, Amount and Status need a card, so they are never touched (rules text comes from the .pck).
using MegaCrit.Sts2.Core.Models;

namespace ModelDump;

internal static class EnchantmentDump
{
    // Presentation switches every enchantment overrides to say whether the card shows an amount or
    // extra text. They are not behaviour.
    private static readonly string[] Static = { "HasExtraCardText", "ShowAmount" };

    /// <summary>Static data of one enchantment (EnchantmentModel.cs:21-460).</summary>
    public static Dictionary<string, object?> DumpEnchantment(EnchantmentModel enchantment) => new()
    {
        ["class"] = enchantment.GetType().Name,
        ["id"] = enchantment.Id.Entry,
        ["vars"] = Dumper.DumpVars(enchantment.DynamicVars.Values),             // :175
        ["overrides"] = Dumper.Overrides(enchantment.GetType(), Static),
        ["consts"] = Dumper.Consts(enchantment.GetType()),
    };
}
