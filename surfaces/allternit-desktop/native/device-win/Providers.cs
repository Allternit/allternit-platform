using System.Globalization;
using System.Text.Json;
using System.Text.Json.Nodes;
using Windows.ApplicationModel.Appointments;
using Windows.ApplicationModel.Contacts;
using Windows.Devices.Geolocation;
using Windows.Security.Authorization.AppCapabilityAccess;

namespace Allternit.DeviceHost;

/// <summary>
/// Calendar, Contacts and Location on WinRT (contract section 3). Windows has no
/// first-party Reminders store, so device.reminders.* answer unknown_method.
///
/// Calendar: reads span every calendar (AllCalendarsReadOnly, "appointments"
/// capability). Writes go to an "Allternit" calendar this app owns
/// (AppCalendarsReadWrite): writing to another calendar needs the restricted
/// appointmentsSystem capability, which is not part of the approved package.
/// So device.calendar.delete removes only events Allternit added.
/// Ids: Appointment.LocalId and Contact.Id (opaque strings).
/// </summary>
internal static class Providers
{
    private const string AppCalendarName = "Allternit";

    private static readonly Dictionary<string, string[]> Methods = new()
    {
        ["calendar"] = new[] { "device.calendar.list", "device.calendar.create", "device.calendar.delete" },
        ["contacts"] = new[] { "device.contacts.search" },
        ["location"] = new[] { "device.location.get" },
    };

    /// <summary>Windows capability names the package declares, per contract capability.</summary>
    private static string WinCapability(string capability) => capability switch
    {
        "calendar" => "appointments",
        "contacts" => "contacts",
        "location" => "location",
        _ => throw new RpcError("bad_params", "capability must be one of calendar, contacts, location."),
    };

    public static string? CapabilityOf(string method) =>
        Methods.FirstOrDefault(kv => kv.Value.Contains(method)).Key;

    /// <summary>available | needs_setup | permission_denied (contract section 1), without prompting.</summary>
    public static string Availability(string capability)
    {
        try
        {
            return AppCapability.Create(WinCapability(capability)).CheckAccess() switch
            {
                AppCapabilityAccessStatus.Allowed => "available",
                AppCapabilityAccessStatus.DeniedByUser or AppCapabilityAccessStatus.DeniedBySystem => "permission_denied",
                // UserPromptRequired: not asked yet. NotDeclaredByApp: the identity package is not registered.
                _ => "needs_setup",
            };
        }
        catch
        {
            return "needs_setup";
        }
    }

    public static JsonObject DescribeEntry(string capability, bool enabled)
    {
        var availability = Availability(capability);
        var setup = new JsonArray();
        if (availability == "needs_setup") setup.Add(Host.HasIdentity() ? "allow_in_desktop_settings" : "register_identity_package");
        return new JsonObject
        {
            ["id"] = capability,
            ["title"] = char.ToUpperInvariant(capability[0]) + capability[1..],
            ["methods"] = new JsonArray(Methods[capability].Select(m => (JsonNode)m).ToArray()),
            ["permissions"] = new JsonArray(WinCapability(capability)),
            ["available"] = availability == "available",
            ["availability"] = availability,
            ["needsSetup"] = setup,
            ["allowFallback"] = false,
            ["enabled"] = enabled,
        };
    }

    /// <summary>--request mode: asks Windows (foreground, started by Desktop). granted | denied | unavailable.</summary>
    public static async Task<string> Request(string capability)
    {
        if (!Host.HasIdentity()) return "unavailable";
        try
        {
            switch (capability)
            {
                case "calendar":
                    await AppointmentManager.RequestStoreAsync(AppointmentStoreAccessType.AllCalendarsReadOnly);
                    break;
                case "contacts":
                    await ContactManager.RequestStoreAsync(ContactStoreAccessType.AllContactsReadOnly);
                    break;
                case "location":
                    var s = await Geolocator.RequestAccessAsync();
                    return s == GeolocationAccessStatus.Allowed ? "granted" : s == GeolocationAccessStatus.Denied ? "denied" : "not_determined";
                default:
                    return "unavailable";
            }
        }
        catch (UnauthorizedAccessException)
        {
            return "denied";
        }
        return Availability(capability) switch
        {
            "available" => "granted",
            "permission_denied" => "denied",
            _ => "not_determined",
        };
    }

    public static Task<JsonNode?> Call(string method, JsonObject p, HostState state) => method switch
    {
        "device.calendar.list" => CalendarList(p),
        "device.calendar.create" => CalendarCreate(p, state),
        "device.calendar.delete" => CalendarDelete(p, state),
        "device.contacts.search" => ContactsSearch(p),
        "device.location.get" => LocationGet(p),
        _ => throw new RpcError("unknown_method", $"Unknown method {method}"),
    };

    // ── params ───────────────────────────────────────────────────────────────

    private static string? Str(JsonObject p, string key) =>
        p[key]?.GetValueKind() == JsonValueKind.String ? p[key]!.GetValue<string>() : null;

    private static string RequiredStr(JsonObject p, string key, int max)
    {
        var s = Str(p, key)?.Trim();
        if (string.IsNullOrEmpty(s)) throw new RpcError("bad_params", $"{key} is required.");
        if (s.Length > max) throw new RpcError("bad_params", $"{key} is longer than {max} characters.");
        return s;
    }

    private static string? OptionalStr(JsonObject p, string key, int max)
    {
        var s = Str(p, key);
        if (s != null && s.Length > max) throw new RpcError("bad_params", $"{key} is longer than {max} characters.");
        return s;
    }

    private static DateTimeOffset Time(JsonObject p, string key)
    {
        var s = Str(p, key);
        if (s == null || !DateTimeOffset.TryParse(s, CultureInfo.InvariantCulture, DateTimeStyles.AssumeLocal, out var t))
            throw new RpcError("bad_params", $"{key} must be an ISO 8601 time.");
        return t;
    }

    private static int Limit(JsonObject p, int max, int fallback)
    {
        if (p["limit"]?.GetValueKind() != JsonValueKind.Number) return fallback;
        return Math.Clamp((int)p["limit"]!.GetValue<double>(), 1, max);
    }

    private static bool Bool(JsonObject p, string key) => p[key]?.GetValueKind() == JsonValueKind.True;

    private static string Iso(DateTimeOffset t) => t.ToString("yyyy-MM-dd'T'HH:mm:sszzz", CultureInfo.InvariantCulture);

    // ── calendar ─────────────────────────────────────────────────────────────

    private static async Task<JsonNode?> CalendarList(JsonObject p)
    {
        var from = Time(p, "from");
        var to = Time(p, "to");
        if (to <= from) throw new RpcError("bad_params", "to must be after from.");
        if (to - from > TimeSpan.FromDays(62)) throw new RpcError("bad_params", "from and to must be at most 62 days apart.");
        var limit = Limit(p, 200, 100);
        var store = await AppointmentManager.RequestStoreAsync(AppointmentStoreAccessType.AllCalendarsReadOnly)
            ?? throw new RpcError("needs_setup", "Calendar access has not been allowed for Allternit yet.");
        var options = new FindAppointmentsOptions { MaxCount = (uint)limit };
        foreach (var prop in new[] { AppointmentProperties.Subject, AppointmentProperties.Location, AppointmentProperties.StartTime, AppointmentProperties.Duration, AppointmentProperties.AllDay })
            options.FetchProperties.Add(prop);
        var found = await store.FindAppointmentsAsync(from, to - from, options);
        var names = new Dictionary<string, string>();
        var events = new JsonArray();
        foreach (var a in found.Take(limit))
        {
            if (!names.TryGetValue(a.CalendarId, out var calName))
            {
                calName = (await store.GetAppointmentCalendarAsync(a.CalendarId))?.DisplayName ?? "";
                names[a.CalendarId] = calName;
            }
            var e = new JsonObject
            {
                ["id"] = a.LocalId,
                ["title"] = a.Subject ?? "",
                ["start"] = Iso(a.StartTime),
                ["end"] = Iso(a.StartTime + a.Duration),
                ["allDay"] = a.AllDay,
                ["calendar"] = calName,
            };
            if (!string.IsNullOrEmpty(a.Location)) e["location"] = a.Location;
            events.Add(e);
        }
        return new JsonObject { ["events"] = events };
    }

    private static async Task<AppointmentStore> WriteStore() =>
        await AppointmentManager.RequestStoreAsync(AppointmentStoreAccessType.AppCalendarsReadWrite)
            ?? throw new RpcError("needs_setup", "Calendar access has not been allowed for Allternit yet.");

    /// <summary>The app's own "Allternit" calendar, made once and remembered in device-host.json.</summary>
    private static async Task<AppointmentCalendar> AppCalendar(AppointmentStore store, HostState state)
    {
        var known = state.AppCalendarId;
        if (!string.IsNullOrEmpty(known))
        {
            var cal = await store.GetAppointmentCalendarAsync(known);
            if (cal != null) return cal;
        }
        foreach (var cal in await store.FindAppointmentCalendarsAsync())
        {
            if (cal.DisplayName != AppCalendarName) continue;
            state.AppCalendarId = cal.LocalId;
            return cal;
        }
        var made = await store.CreateAppointmentCalendarAsync(AppCalendarName);
        state.AppCalendarId = made.LocalId;
        return made;
    }

    private static async Task<JsonNode?> CalendarCreate(JsonObject p, HostState state)
    {
        var title = RequiredStr(p, "title", 200);
        var start = Time(p, "start");
        var end = p["end"] == null ? start.AddHours(1) : Time(p, "end");
        if (end <= start) throw new RpcError("bad_params", "end must be after start.");
        var location = OptionalStr(p, "location", 200);
        var notes = OptionalStr(p, "notes", 2000);
        var store = await WriteStore();
        var cal = await AppCalendar(store, state);
        var a = new Appointment { Subject = title, StartTime = start, Duration = end - start, AllDay = Bool(p, "allDay") };
        if (location != null) a.Location = location;
        if (notes != null) a.Details = notes;
        await cal.SaveAppointmentAsync(a);
        return new JsonObject { ["created"] = true, ["id"] = a.LocalId, ["calendar"] = cal.DisplayName };
    }

    private static async Task<JsonNode?> CalendarDelete(JsonObject p, HostState state)
    {
        var id = RequiredStr(p, "id", 200);
        var store = await WriteStore();
        var a = await store.GetAppointmentAsync(id)
            ?? throw new RpcError("not_found", "No event with that id that Allternit can delete. On Windows, Allternit can delete only events it added (in its Allternit calendar).");
        var cal = await store.GetAppointmentCalendarAsync(a.CalendarId)
            ?? throw new RpcError("not_found", "No event with that id that Allternit can delete.");
        await cal.DeleteAppointmentAsync(a.LocalId);
        return new JsonObject { ["deleted"] = true, ["id"] = id, ["title"] = a.Subject ?? "" };
    }

    // ── contacts ─────────────────────────────────────────────────────────────

    private static async Task<JsonNode?> ContactsSearch(JsonObject p)
    {
        var query = RequiredStr(p, "query", 100);
        var limit = Limit(p, 50, 20);
        var store = await ContactManager.RequestStoreAsync(ContactStoreAccessType.AllContactsReadOnly)
            ?? throw new RpcError("needs_setup", "Contacts access has not been allowed for Allternit yet.");
        var reader = store.GetContactReader(new ContactQueryOptions(query, ContactQuerySearchFields.All));
        var contacts = new JsonArray();
        while (contacts.Count < limit)
        {
            var batch = await reader.ReadBatchAsync();
            if (batch.Contacts.Count == 0) break;
            foreach (var c in batch.Contacts)
            {
                if (contacts.Count >= limit) break;
                contacts.Add(new JsonObject
                {
                    ["id"] = c.Id,
                    ["name"] = string.IsNullOrEmpty(c.DisplayName) ? c.FullName ?? "" : c.DisplayName,
                    ["phones"] = new JsonArray(c.Phones.Select(x => (JsonNode)x.Number).ToArray()),
                    ["emails"] = new JsonArray(c.Emails.Select(x => (JsonNode)x.Address).ToArray()),
                });
            }
        }
        return new JsonObject { ["contacts"] = contacts };
    }

    // ── location ─────────────────────────────────────────────────────────────

    private static async Task<JsonNode?> LocationGet(JsonObject p)
    {
        var precision = Str(p, "precision") ?? "approximate";
        if (precision is not ("approximate" or "precise")) throw new RpcError("bad_params", "precision must be approximate or precise.");
        var access = await Geolocator.RequestAccessAsync();
        if (access == GeolocationAccessStatus.Denied) throw new RpcError("permission_denied", "Windows location access is off for Allternit.");
        if (access != GeolocationAccessStatus.Allowed) throw new RpcError("needs_setup", "Location access has not been allowed for Allternit yet.");
        var precise = precision == "precise";
        var geo = new Geolocator { DesiredAccuracy = precise ? PositionAccuracy.High : PositionAccuracy.Default };
        Geoposition pos;
        try
        {
            pos = await geo.GetGeopositionAsync(TimeSpan.FromMinutes(1), TimeSpan.FromSeconds(15));
        }
        catch (Exception e) when (e is not UnauthorizedAccessException)
        {
            throw new RpcError("device_failed", "Windows could not find this PC's location.");
        }
        var point = pos.Coordinate.Point.Position;
        var accuracy = pos.Coordinate.Accuracy;
        // Approximate is rounded to about 1 km (two decimals), as on the Mac and iPhone.
        return new JsonObject
        {
            ["lat"] = precise ? point.Latitude : Math.Round(point.Latitude, 2),
            ["lon"] = precise ? point.Longitude : Math.Round(point.Longitude, 2),
            ["accuracy_m"] = precise ? Math.Round(accuracy) : Math.Max(1000, Math.Round(accuracy)),
            ["precision"] = precision,
        };
    }
}
