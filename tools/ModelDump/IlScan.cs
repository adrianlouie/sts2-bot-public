// IlScan: reads what a method touches (members and literals) from its IL, without running it.
//
// Monster branch conditions and some weights are C# lambdas that need a live fight to evaluate
// (`() => base.Creature.SlotName == "first"`). They cannot become data, but what they read is a
// strong hint for whoever translates them by hand (plan step 4.3). A shallow scan is enough: it
// does not follow calls, only lists them. It never throws; anything it cannot read is skipped.
using System.Reflection;
using System.Reflection.Emit;
using System.Runtime.CompilerServices;

namespace ModelDump;

/// <summary>One decoded IL operand in order: a string literal (<c>Text</c>) or a resolved member (<c>Member</c>).</summary>
internal readonly record struct IlItem(OpCode Op, MemberInfo? Member, string? Text);

internal static class IlScan
{
    private static readonly Dictionary<short, OpCode> OpCodesByValue = typeof(OpCodes)
        .GetFields(BindingFlags.Public | BindingFlags.Static)
        .Select(f => (OpCode)f.GetValue(null)!)
        .ToDictionary(o => o.Value);

    /// <summary>
    /// Members referenced (<c>DeclaringType.Member</c>, sorted, System.* dropped) and literals
    /// (numbers and strings, sorted) of <paramref name="method"/>. For an async method the scan
    /// follows its state machine's <c>MoveNext</c>, where the body actually lives.
    /// </summary>
    public static (List<string> Reads, List<object> Literals) Refs(MethodBase? method)
    {
        var reads = new SortedSet<string>(StringComparer.Ordinal);
        var numbers = new SortedSet<double>();
        var strings = new SortedSet<string>(StringComparer.Ordinal);
        try
        {
            if (method is not null) Walk(Unwrap(method), reads, numbers, strings);
        }
        catch (Exception)
        {
            // A body we cannot decode is reported as empty rather than failing the dump.
        }
        var literals = new List<object>();
        literals.AddRange(numbers.Select(n => n == Math.Floor(n) && Math.Abs(n) < 1e15 ? (object)(long)n : n));
        literals.AddRange(strings);
        return (reads.ToList(), literals);
    }

    /// <summary>
    /// The member and string operands of <paramref name="method"/> in IL order (an async method is
    /// followed into its state machine). Order matters to callers that pair a delegate with the string
    /// that follows it (an event handler with its option key). Never throws; an undecodable body gives
    /// the items read so far.
    /// </summary>
    public static List<IlItem> Trace(MethodBase? method)
    {
        var items = new List<IlItem>();
        try
        {
            if (method is not null)
                Walk(Unwrap(method), new SortedSet<string>(), new SortedSet<double>(), new SortedSet<string>(), items);
        }
        catch (Exception)
        {
            // Same rule as Refs: a body we cannot decode is reported as far as it was read.
        }
        return items;
    }

    private static MethodBase Unwrap(MethodBase method)
    {
        var attribute = method.GetCustomAttribute<AsyncStateMachineAttribute>();
        const BindingFlags all = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic;
        return attribute?.StateMachineType.GetMethod("MoveNext", all) ?? method;
    }

    private static void Walk(MethodBase method, SortedSet<string> reads, SortedSet<double> numbers, SortedSet<string> strings, List<IlItem>? items = null)
    {
        byte[]? il = method.GetMethodBody()?.GetILAsByteArray();
        if (il is null) return;
        Module module = method.Module;
        int i = 0;
        while (i < il.Length)
        {
            short code = il[i++];
            if (code == 0xFE) code = (short)(0xFE00 | il[i++]);
            if (!OpCodesByValue.TryGetValue(code, out OpCode op)) return; // unknown opcode: stop
            switch (op.OperandType)
            {
                case OperandType.InlineNone:
                    int constant = op.Name!.StartsWith("ldc.i4.", StringComparison.Ordinal) ? SmallConstant(op) : int.MinValue;
                    if (constant != int.MinValue) numbers.Add(constant);
                    break;
                case OperandType.ShortInlineI:
                    if (op == OpCodes.Ldc_I4_S) numbers.Add((sbyte)il[i]);
                    i += 1;
                    break;
                case OperandType.ShortInlineVar or OperandType.ShortInlineBrTarget:
                    i += 1;
                    break;
                case OperandType.InlineVar:
                    i += 2;
                    break;
                case OperandType.InlineI:
                    if (op == OpCodes.Ldc_I4) numbers.Add(BitConverter.ToInt32(il, i));
                    i += 4;
                    break;
                case OperandType.InlineI8:
                    if (op == OpCodes.Ldc_I8) numbers.Add(BitConverter.ToInt64(il, i));
                    i += 8;
                    break;
                case OperandType.ShortInlineR:
                    numbers.Add(Math.Round(BitConverter.ToSingle(il, i), 6));
                    i += 4;
                    break;
                case OperandType.InlineR:
                    numbers.Add(BitConverter.ToDouble(il, i));
                    i += 8;
                    break;
                case OperandType.InlineString:
                    TryAdd(() =>
                    {
                        string text = module.ResolveString(BitConverter.ToInt32(il, i));
                        strings.Add(text);
                        items?.Add(new IlItem(op, null, text));
                    });
                    i += 4;
                    break;
                case OperandType.InlineMethod or OperandType.InlineField or OperandType.InlineTok:
                    int token = BitConverter.ToInt32(il, i);
                    TryAdd(() =>
                    {
                        MemberInfo? member = module.ResolveMember(token, null, null);
                        AddMember(member, reads);
                        items?.Add(new IlItem(op, member, null));
                    });
                    i += 4;
                    break;
                case OperandType.InlineSwitch:
                    int count = BitConverter.ToInt32(il, i);
                    i += 4 + 4 * count;
                    break;
                default: // InlineBrTarget, InlineSig, InlineType: four bytes, nothing we record
                    i += 4;
                    break;
            }
        }
    }

    private static int SmallConstant(OpCode op) => op.Name switch
    {
        "ldc.i4.m1" => -1,
        var name when name!.StartsWith("ldc.i4.", StringComparison.Ordinal) && name.Length == 8 && char.IsDigit(name[^1]) => name[^1] - '0',
        _ => int.MinValue,
    };

    private static void AddMember(MemberInfo? member, SortedSet<string> reads)
    {
        if (member?.DeclaringType is not { } type) return;
        if (type.Namespace?.StartsWith("System", StringComparison.Ordinal) == true) return;
        // Compiler-generated members (`<>1__state`, `<>t__builder`, `<>9__lambda`) are plumbing.
        if (member.Name.StartsWith('<')) return;
        reads.Add($"{type.Name}.{member.Name}");
    }

    private static void TryAdd(Action add)
    {
        try { add(); }
        catch (Exception) { /* an operand that does not resolve is simply not recorded */ }
    }
}
