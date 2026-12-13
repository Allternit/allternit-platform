// Allternit device host for Windows (CONTRACT-device-mac-2026-12-11, step 17).
//
// Modes (one per start):
//   --serve                   (default) the named-pipe server Desktop talks to
//   --request <capability>    asks Windows for calendar|contacts|location, prints one
//                             JSON line {capability, status}, exits 0 granted, 1 denied, 2 error
//   --register <msix>         registers the sparse identity package with this exe's
//                             folder as its external location; prints {registered, version}
//   --unregister              removes the sparse package (uninstall)
//   --describe                prints device.describe as one JSON line and exits (CI smoke)
//   --pipe-name               prints the pipe path this user's host listens on
using System.Text.Json.Nodes;
using Windows.Management.Deployment;

namespace Allternit.DeviceHost;

internal static class Program
{
    public const string PackageName = "Allternit.DeviceHost";

    [STAThread]
    private static int Main(string[] args)
    {
        try
        {
            return MainAsync(args).GetAwaiter().GetResult();
        }
        catch (Exception e)
        {
            Console.Out.WriteLine(new JsonObject { ["error"] = new JsonObject { ["code"] = "device_failed", ["message"] = e.Message } }.ToJsonString());
            return 2;
        }
    }

    private static async Task<int> MainAsync(string[] args)
    {
        var mode = args.Length > 0 ? args[0] : "--serve";
        var state = new HostState();
        switch (mode)
        {
            case "--request":
                return await RequestMode(args.Length > 1 ? args[1] : "");
            case "--register":
                return await RegisterMode(args.Length > 1 ? args[1] : "");
            case "--unregister":
                return await UnregisterMode();
            case "--describe":
                Console.Out.WriteLine(new Host(state).Describe().ToJsonString());
                return 0;
            case "--pipe-name":
                Console.Out.WriteLine(PipeServer.PipePath(HostState.PipeName()));
                return 0;
            case "--serve":
                // One host per user: a second start exits at once.
                using (var mutex = new Mutex(true, @"Local\allternit-device-host", out var first))
                {
                    if (!first) return 0;
                    state.Save(); // writes installId + pipe so Desktop can find it
                    await new PipeServer(HostState.PipeName(), new Host(state)).RunAsync();
                    return 0;
                }
            default:
                Console.Error.WriteLine($"Unknown mode {mode}");
                return 2;
        }
    }

    private static async Task<int> RequestMode(string capability)
    {
        string status;
        try
        {
            status = await Providers.Request(capability);
        }
        catch (Exception)
        {
            status = "unavailable";
        }
        Console.Out.WriteLine(new JsonObject { ["capability"] = capability, ["status"] = status }.ToJsonString());
        return status == "granted" ? 0 : status is "denied" or "restricted" ? 1 : 2;
    }

    private static async Task<int> RegisterMode(string msix)
    {
        if (!File.Exists(msix)) throw new FileNotFoundException("Sparse package not found.", msix);
        var external = AppContext.BaseDirectory.TrimEnd('\\') + "\\";
        var pm = new PackageManager();
        var wanted = ManifestVersion(msix);
        foreach (var p in pm.FindPackagesForUser(string.Empty))
        {
            if (p.Id.Name != PackageName) continue;
            var v = p.Id.Version;
            var have = new Version(v.Major, v.Minor, v.Build, v.Revision);
            // Same or newer version already registered at this location: nothing to do.
            if (wanted != null && have >= wanted && string.Equals(ExternalPath(p), external, StringComparison.OrdinalIgnoreCase))
            {
                Console.Out.WriteLine(new JsonObject { ["registered"] = true, ["version"] = have.ToString(), ["changed"] = false }.ToJsonString());
                return 0;
            }
        }
        var options = new AddPackageOptions { ExternalLocationUri = new Uri(external), ForceUpdateFromAnyVersion = true };
        var result = await pm.AddPackageByUriAsync(new Uri(msix), options);
        if (result.ExtendedErrorCode != null)
        {
            Console.Out.WriteLine(new JsonObject { ["registered"] = false, ["error"] = new JsonObject { ["code"] = "device_failed", ["message"] = result.ErrorText } }.ToJsonString());
            return 2;
        }
        Console.Out.WriteLine(new JsonObject { ["registered"] = true, ["version"] = wanted?.ToString(), ["changed"] = true }.ToJsonString());
        return 0;
    }

    private static async Task<int> UnregisterMode()
    {
        var pm = new PackageManager();
        foreach (var p in pm.FindPackagesForUser(string.Empty))
        {
            if (p.Id.Name != PackageName) continue;
            await pm.RemovePackageAsync(p.Id.FullName);
        }
        Console.Out.WriteLine(new JsonObject { ["registered"] = false }.ToJsonString());
        return 0;
    }

    private static string ExternalPath(Windows.ApplicationModel.Package p)
    {
        try
        {
            return (p.EffectiveExternalLocation?.Path ?? "").TrimEnd('\\') + "\\";
        }
        catch
        {
            return "";
        }
    }

    /// <summary>The Identity Version inside the .msix (its AppxManifest.xml), or null.</summary>
    private static Version? ManifestVersion(string msix)
    {
        try
        {
            using var zip = System.IO.Compression.ZipFile.OpenRead(msix);
            var entry = zip.GetEntry("AppxManifest.xml");
            if (entry == null) return null;
            using var s = entry.Open();
            var doc = System.Xml.Linq.XDocument.Load(s);
            var id = doc.Root?.Elements().FirstOrDefault(e => e.Name.LocalName == "Identity");
            return Version.TryParse(id?.Attribute("Version")?.Value, out var v) ? v : null;
        }
        catch
        {
            return null;
        }
    }
}
