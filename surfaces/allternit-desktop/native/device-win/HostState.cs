using System.Security.Principal;
using System.Text.Json.Nodes;

namespace Allternit.DeviceHost;

/// <summary>
/// %LOCALAPPDATA%\Allternit\device-host.json: the install id, the pipe name, the
/// switches and the app calendar id. The host owns the file (contract section 6):
/// Desktop reads it to find the pipe and changes switches only through
/// device.access.set. Re-read on every call, so a switch turned off takes effect
/// on the next call.
/// </summary>
internal sealed class HostState
{
    public static readonly string[] Capabilities = { "calendar", "contacts", "location" };
    private readonly object gate = new();

    public static string FilePath() =>
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Allternit", "device-host.json");

    /// <summary>
    /// allternit-device-&lt;user SID&gt;-&lt;random key&gt;: one pipe per Windows user.
    /// The key is made once per install and kept in this user-only file, so
    /// another local user cannot guess the name and create the pipe first
    /// (FirstPipeInstance would then stop the host from starting).
    /// </summary>
    public string PipeName()
    {
        lock (gate)
        {
            var o = Read();
            if (o["pipeKey"]?.GetValue<string>() is not { Length: 32 } key)
            {
                key = Convert.ToHexString(System.Security.Cryptography.RandomNumberGenerator.GetBytes(16)).ToLowerInvariant();
                o["pipeKey"] = key;
                Write(o);
            }
            return "allternit-device-" + (WindowsIdentity.GetCurrent().User?.Value ?? Environment.UserName) + "-" + key;
        }
    }

    private JsonObject Read()
    {
        try
        {
            return JsonNode.Parse(File.ReadAllText(FilePath())) as JsonObject ?? new JsonObject();
        }
        catch
        {
            return new JsonObject();
        }
    }

    private static void Write(JsonObject o)
    {
        var path = FilePath();
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        var tmp = path + ".tmp";
        File.WriteAllText(tmp, o.ToJsonString(new System.Text.Json.JsonSerializerOptions { WriteIndented = true }));
        File.Move(tmp, path, overwrite: true);
    }

    /// <summary>Makes the install id once per install (lowercase UUID) and records the pipe name.</summary>
    public void Save()
    {
        var pipe = PipeServer.PipePath(PipeName());
        lock (gate)
        {
            var o = Read();
            if (o["installId"]?.GetValue<string>() is not { Length: > 0 }) o["installId"] = Guid.NewGuid().ToString().ToLowerInvariant();
            o["pipe"] = pipe;
            if (o["access"] is not JsonObject) o["access"] = new JsonObject();
            Write(o);
        }
    }

    public string InstallId()
    {
        lock (gate)
        {
            var o = Read();
            if (o["installId"]?.GetValue<string>() is { Length: > 0 } id) return id;
            id = Guid.NewGuid().ToString().ToLowerInvariant();
            o["installId"] = id;
            Write(o);
            return id;
        }
    }

    public bool IsOn(string capability)
    {
        lock (gate)
        {
            return Read()["access"]?[capability]?.GetValue<bool>() == true;
        }
    }

    public JsonObject Snapshot()
    {
        lock (gate)
        {
            var access = Read()["access"] as JsonObject;
            var o = new JsonObject();
            foreach (var c in Capabilities) o[c] = access?[c]?.GetValue<bool>() == true;
            return o;
        }
    }

    public void Set(string capability, bool enabled)
    {
        lock (gate)
        {
            var o = Read();
            var access = o["access"] as JsonObject ?? new JsonObject();
            access[capability] = enabled;
            o["access"] = access;
            Write(o);
        }
    }

    public string? AppCalendarId
    {
        get { lock (gate) return Read()["appCalendarId"]?.GetValue<string>(); }
        set { lock (gate) { var o = Read(); o["appCalendarId"] = value; Write(o); } }
    }
}
