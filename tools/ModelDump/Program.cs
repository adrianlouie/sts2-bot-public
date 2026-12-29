// Entry point of ModelDump: reads cards, relics, potions, powers, events, monsters, encounters and acts
// out of the game's own assembly, by reflection, and writes them as one JSON file. Sits at the very start of the offline data flow
// (game DLL -> this dump -> bot/extract -> data/<version>/).
//
// The game normally fills ModelDb inside the Godot engine. ModelDb.Init() cannot run without it
// (it needs ModManager, ModelDb.cs:389), so we inject each model type ourselves (ModelDb.cs:404).
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.Loader;

namespace ModelDump;

internal static class Program
{
    private static int Main(string[] args)
    {
        string? dataDir = null;
        string? outPath = null;
        for (int i = 0; i < args.Length - 1; i++)
        {
            if (args[i] == "--data-dir") dataDir = args[i + 1];
            if (args[i] == "--out") outPath = args[i + 1];
        }
        if (dataDir is null || outPath is null)
        {
            Console.Error.WriteLine("usage: ModelDump --data-dir <game data dir> --out <file.json>");
            return 2;
        }

        // The game's DLLs are referenced but not copied (Private=false), so resolve them from the
        // game folder. This must be registered before any method that touches a game type is
        // jitted, which is why the real work is in Run and Main references no game type.
        AssemblyLoadContext.Default.Resolving += (context, name) =>
        {
            string candidate = Path.Combine(dataDir, name.Name + ".dll");
            return File.Exists(candidate) ? context.LoadFromAssemblyPath(candidate) : null;
        };

        return Run(dataDir, outPath);
    }

    // NoInlining keeps the jit from compiling game-type references into Main.
    [MethodImpl(MethodImplOptions.NoInlining)]
    private static int Run(string dataDir, string outPath)
    {
        var failures = new List<string>();
        Dumper.InjectAllModels(failures);
        var document = Dumper.Build(dataDir, failures);
        if (failures.Count > 0)
        {
            Console.Error.WriteLine($"{failures.Count} model(s) failed:");
            foreach (string failure in failures) Console.Error.WriteLine("  " + failure);
            return 1;
        }
        Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(outPath))!);
        File.WriteAllText(outPath, Dumper.ToJson(document));
        foreach (string note in Dumper.Notes) Console.WriteLine("  note: " + note);
        Console.WriteLine($"wrote {outPath}");
        return 0;
    }
}
