using System.Text.Json;
using System.Text.Json.Nodes;
using Windows.ApplicationModel;

namespace Allternit.DeviceHost;

/// <summary>An error the contract names (section 4): sent as {id, error:{code, message}}.</summary>
internal sealed class RpcError : Exception
{
    public string Code { get; }
    public RpcError(string code, string message) : base(message) => Code = code;
}

/// <summary>Routes one request line to describe, access.set or a provider (contract sections 1, 3, 6, 9).</summary>
internal sealed class Host
{
    /// <summary>describe.version (contract section 10). 1 = the first Windows host.</summary>
    public const int ProtocolVersion = 1;
    public const string DesktopPrincipal = "runtime:desktop";
    private static readonly string[] PrincipalPrefixes = { "bot:", "mcp:", "runtime:", "workflow:", "local:" };
    private readonly HostState state;

    public Host(HostState state) => this.state = state;

    public async Task<string> Handle(string line)
    {
        JsonNode? id = null;
        try
        {
            if (JsonNode.Parse(line) is not JsonObject req || req["method"]?.GetValueKind() != JsonValueKind.String)
                return Encode(null, null, new RpcError("bad_request", "Expected {id, method, params}."));
            id = req["id"]?.DeepClone();
            var method = req["method"]!.GetValue<string>();
            var p = req["params"] as JsonObject ?? new JsonObject();
            return Encode(id, await Dispatch(method, p), null);
        }
        catch (JsonException)
        {
            return Encode(null, null, new RpcError("bad_request", "Expected {id, method, params}."));
        }
        catch (RpcError e)
        {
            return Encode(id, null, e);
        }
        catch (UnauthorizedAccessException)
        {
            return Encode(id, null, new RpcError("permission_denied", "Windows denied access for Allternit."));
        }
        catch (Exception e)
        {
            return Encode(id, null, new RpcError("device_failed", e.Message));
        }
    }

    private async Task<JsonNode?> Dispatch(string method, JsonObject p)
    {
        if (method == "device.describe") return Describe();
        if (method == "device.access.set") return AccessSet(p);
        if (method == "device.host.quit")
        {
            // Desktop restarts the host after registering the identity package (a running
            // process does not gain identity). Desktop only.
            if (Principal(p) != DesktopPrincipal) throw new RpcError("permission_denied", "Only Allternit Desktop can restart the device host.");
            _ = Task.Run(async () => { await Task.Delay(200); Environment.Exit(0); });
            return new JsonObject { ["quitting"] = true };
        }
        var capability = Providers.CapabilityOf(method);
        if (capability == null) throw new RpcError("unknown_method", $"Unknown method {method}");
        // Same order as the Mac registry: principal, then the switch (re-read now), then Windows access.
        var principal = Principal(p);
        if (principal == null || !PrincipalPrefixes.Any(principal.StartsWith) || principal.Length > 200)
            throw new RpcError("permission_denied", "This request did not say which agent is asking.");
        if (!state.IsOn(capability))
            throw new RpcError("device_access_off", $"{capability} is turned off for this PC in Allternit Desktop Settings > Device Access.");
        return await Providers.Call(method, p, state);
    }

    private static string? Principal(JsonObject p) =>
        p["principal"]?.GetValueKind() == JsonValueKind.String ? p["principal"]!.GetValue<string>() : null;

    /// <summary>Only Desktop changes a switch (a missing principal is Desktop, as on the Mac host).</summary>
    private JsonObject AccessSet(JsonObject p)
    {
        var principal = Principal(p);
        if (principal != null && principal != DesktopPrincipal)
            throw new RpcError("permission_denied", "Only Allternit Desktop can change this PC's Device Access switches.");
        var cap = p["capability"]?.GetValueKind() == JsonValueKind.String ? p["capability"]!.GetValue<string>() : "";
        if (!HostState.Capabilities.Contains(cap))
            throw new RpcError(cap == "reminders" ? "unknown_method" : "bad_params", "capability must be one of calendar, contacts, location.");
        if (p["enabled"]?.GetValueKind() is not (JsonValueKind.True or JsonValueKind.False))
            throw new RpcError("bad_params", "enabled must be true or false.");
        state.Set(cap, p["enabled"]!.GetValue<bool>());
        return new JsonObject { ["capability"] = cap, ["enabled"] = state.IsOn(cap), ["access"] = state.Snapshot() };
    }

    /// <summary>Same envelope as the Mac host's device.describe (contract section 1), platform "windows".</summary>
    public JsonObject Describe()
    {
        var v = Environment.OSVersion.Version;
        var access = state.Snapshot();
        var caps = new JsonObject();
        foreach (var c in HostState.Capabilities) caps[c] = Providers.DescribeEntry(c, access[c]!.GetValue<bool>());
        return new JsonObject
        {
            ["ok"] = true,
            ["route"] = "official",
            ["verified"] = true,
            ["version"] = ProtocolVersion,
            ["detail"] = new JsonObject
            {
                ["device"] = "windows",
                ["platform"] = "windows",
                ["serial"] = "win:" + state.InstallId(),
                ["os"] = $"Windows {v.Major}.{v.Minor}.{v.Build}",
                ["foreground"] = false,
                ["packaged"] = HasIdentity(),
                ["access"] = access,
                ["capabilities"] = caps,
            },
        };
    }

    /// <summary>True when this process runs with the sparse package's identity.</summary>
    public static bool HasIdentity()
    {
        try
        {
            return Package.Current != null;
        }
        catch
        {
            return false; // InvalidOperationException: no package identity
        }
    }

    private static string Encode(JsonNode? id, JsonNode? result, RpcError? error)
    {
        var o = new JsonObject { ["id"] = id };
        if (error != null) o["error"] = new JsonObject { ["code"] = error.Code, ["message"] = error.Message };
        else o["result"] = result;
        return o.ToJsonString();
    }
}
