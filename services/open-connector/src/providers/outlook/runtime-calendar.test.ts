import { describe, expect, it } from "vitest";

import { validateActionInput } from "../../core/validation.ts";
import { outlookActions } from "./actions.ts";
import { executors, outlookActionHandlers } from "./executors.ts";
import { outlookOAuthScopes } from "./scopes.ts";

interface GraphRequest {
  method: string;
  url: URL;
  headers: Headers;
  body?: Record<string, unknown>;
}

// Only the network edge is faked: Microsoft Graph, with a synthetic calendar.
function graph(respond: (request: GraphRequest) => { status?: number; body?: unknown }) {
  const requests: GraphRequest[] = [];
  const fetcher = (async (url: string, init: RequestInit) => {
    const request: GraphRequest = {
      method: String(init.method),
      url: new URL(url),
      headers: new Headers(init.headers),
      body: init.body ? JSON.parse(String(init.body)) : undefined,
    };
    requests.push(request);
    const { status = 200, body } = respond(request);
    return new Response(status === 204 ? null : JSON.stringify(body ?? {}), { status });
  }) as typeof fetch;
  return { requests, fetcher, deps: { accessToken: "synthetic", fetcher } };
}

const denied = {
  status: 403,
  body: { error: { code: "ErrorAccessDenied", message: "Access is denied. Check credentials and try again." } },
};
const utc = (dateTime: string) => ({ dateTime: `${dateTime}.0000000`, timeZone: "UTC" });
const range = { timeMin: "2026-03-01T00:00:00-06:00", timeMax: "2026-03-15T00:00:00-05:00" };
const meeting = {
  id: "e1",
  subject: "Plan",
  isAllDay: false,
  showAs: "busy",
  start: utc("2026-03-02T15:00:00"),
  end: utc("2026-03-02T16:00:00"),
};

interface EventList {
  events: Array<Record<string, unknown>>;
  summaryView: Array<Record<string, unknown>>;
  calendarsQueried: unknown[];
  errorsByCalendar: Record<string, { code: string }>;
}

describe("outlook calendar listing", () => {
  it("merges every calendar and page, with occurrences, zones and all-day days", async () => {
    const next = "https://graph.microsoft.com/v1.0/me/calendars/work/calendarView?$skip=1";
    const { requests, deps } = graph(({ url }) => {
      if (url.pathname === "/v1.0/me/calendars") {
        return {
          body: {
            value: [
              { id: "work", name: "Calendar", isDefaultCalendar: true, canEdit: true },
              { id: "days", name: "Holidays", canEdit: false },
            ],
          },
        };
      }
      if (url.pathname.includes("/days/")) {
        return {
          body: {
            value: [
              {
                id: "h1",
                subject: "Founders day",
                isAllDay: true,
                showAs: "free",
                start: utc("2026-03-09T00:00:00"),
                end: utc("2026-03-10T00:00:00"),
              },
            ],
          },
        };
      }
      if (url.searchParams.has("$skip")) {
        return {
          body: {
            value: [
              {
                ...meeting,
                id: "o2",
                type: "occurrence",
                seriesMasterId: "series",
                originalStart: "2026-03-09T14:00:00Z",
                start: utc("2026-03-09T14:00:00"),
                end: utc("2026-03-09T15:00:00"),
              },
            ],
          },
        };
      }
      return { body: { value: [{ ...meeting, id: "o1", seriesMasterId: "series" }], "@odata.nextLink": next } };
    });

    const result = (await outlookActionHandlers.list_events_all_calendars(
      { ...range, timeZone: "America/Chicago" },
      deps,
    )) as EventList;

    expect(result.events.map((event) => event.id)).toEqual(["o1", "h1", "o2"]);
    // 09:00 in Chicago on both sides of the March 8 clock change.
    expect(result.events[0].start).toEqual({ dateTime: "2026-03-02T09:00:00-06:00", timeZone: "America/Chicago" });
    expect(result.events[2]).toMatchObject({
      recurringEventId: "series",
      start: { dateTime: "2026-03-09T09:00:00-05:00", timeZone: "America/Chicago" },
      originalStartTime: { dateTime: "2026-03-09T09:00:00-05:00", timeZone: "America/Chicago" },
    });
    expect(result.events[1]).toMatchObject({
      start: { date: "2026-03-09" },
      end: { date: "2026-03-10" },
      sourceCalendar: { calendarId: "days", summary: "Holidays", accessRole: "reader" },
    });
    expect(result.summaryView[1]).toMatchObject({ eventId: "h1", allDay: true });
    expect(result.errorsByCalendar).toEqual({});

    const view = requests.find(({ url }) => url.pathname.endsWith("/work/calendarView"))!;
    expect(view.url.searchParams.get("startDateTime")).toBe("2026-03-01T06:00:00.000Z");
    expect(view.headers.get("prefer")).toContain('outlook.timezone="UTC"');
  });

  it("keeps the readable calendars when one fails", async () => {
    const { deps } = graph(({ url }) =>
      url.pathname.includes("/broken/")
        ? { status: 404, body: { error: { code: "ErrorItemNotFound", message: "Not found" } } }
        : { body: { value: [meeting] } },
    );
    const result = (await outlookActionHandlers.list_events_all_calendars(
      { ...range, calendarIds: ["primary", "broken"] },
      deps,
    )) as EventList;
    expect(result.events).toHaveLength(1);
    expect(result.errorsByCalendar.broken.code).toBe("not_found");
  });

  it("refuses a range without an offset", async () => {
    const { requests, deps } = graph(() => ({}));
    await expect(
      outlookActionHandlers.list_events_all_calendars({ ...range, timeMin: "2026-03-01T00:00:00" }, deps),
    ).rejects.toThrow(/offset/);
    expect(requests).toHaveLength(0);
  });
});

describe("outlook connection without the calendar permission", () => {
  const event = {
    start: { dateTime: "2026-03-02T09:00:00Z" },
    end: { dateTime: "2026-03-02T10:00:00Z" },
  };
  const oldConnection = () =>
    graph(({ url }) => (url.pathname.includes("/calendar") ? denied : { body: { value: [{ id: "m1" }] } }));
  const run = (action: string, input: unknown, fetcher: typeof fetch) =>
    executors[`outlook.${action}`]!(input, {
      fetcher,
      getCredential: async () => ({
        authType: "oauth2",
        accessToken: "synthetic",
        tokenType: "Bearer",
        profile: { accountId: "a", displayName: "a", grantedScopes: [] },
        metadata: {},
      }),
    });

  it.each([
    ["list_events_all_calendars", range],
    ["list_events_all_calendars", { ...range, calendarIds: ["work"] }],
    ["get_event", { calendarId: "primary", eventId: "e1" }],
    ["create_event", { calendarId: "primary", event }],
    ["patch_event", { calendarId: "primary", eventId: "e1", event: { summary: "New" } }],
    ["delete_event", { calendarId: "primary", eventId: "e1" }],
  ])("%s asks to reconnect", async (action, input) => {
    const result = await run(action, input, oldConnection().fetcher);
    expect(result.ok).toBe(false);
    expect(result.error?.code).toBe("authorization_failed");
    expect(result.error?.message).toMatch(/Reconnect Outlook/);
  });

  it("still reads mail", async () => {
    const result = await run("list_messages", {}, oldConnection().fetcher);
    expect(result).toEqual({ ok: true, output: { messages: [{ id: "m1" }], nextLink: null } });
  });

  it("does not ask to reconnect for one read-only calendar", async () => {
    const { fetcher } = graph(({ method }) => (method === "GET" ? { body: { value: [{ id: "work" }] } } : denied));
    const result = await run("delete_event", { calendarId: "team", eventId: "e1" }, fetcher);
    expect(result.error?.code).toBe("invalid_input");
    expect(result.error?.message).toMatch(/Access is denied/);
  });

  it("asks for the permission on a new sign-in, next to the mail permissions", () => {
    expect(outlookOAuthScopes).toEqual(expect.arrayContaining(["Calendars.ReadWrite", "Mail.ReadWrite", "Mail.Send"]));
  });
});

describe("outlook calendar changes", () => {
  it("creates an event at the wall-clock time of its zone", async () => {
    const { requests, deps } = graph(() => ({
      status: 201,
      body: {
        ...meeting,
        attendees: [
          { emailAddress: { address: "sam@example.com" }, type: "optional", status: { response: "tentativelyAccepted" } },
        ],
      },
    }));
    const input = {
      calendarId: "primary",
      event: {
        summary: "Plan",
        start: { dateTime: "2026-03-02T15:00:00Z", timeZone: "America/Chicago" },
        end: { dateTime: "2026-03-02T10:00:00-06:00", timeZone: "America/Chicago" },
        attendees: [{ email: "sam@example.com", optional: true }],
      },
    };
    const action = outlookActions.find(({ id }) => id === "outlook.create_event")!;
    expect(validateActionInput(action, input).valid).toBe(true);

    const created = await outlookActionHandlers.create_event(input, deps);
    expect(requests[0].method).toBe("POST");
    expect(requests[0].url.pathname).toBe("/v1.0/me/calendar/events");
    expect(requests[0].body).toEqual({
      subject: "Plan",
      isAllDay: false,
      start: { dateTime: "2026-03-02T09:00:00", timeZone: "America/Chicago" },
      end: { dateTime: "2026-03-02T10:00:00", timeZone: "America/Chicago" },
      attendees: [{ emailAddress: { address: "sam@example.com" }, type: "optional" }],
    });
    expect(created).toMatchObject({
      id: "e1",
      status: "confirmed",
      start: { dateTime: "2026-03-02T09:00:00-06:00", timeZone: "America/Chicago" },
      attendees: [{ email: "sam@example.com", optional: true, responseStatus: "tentative" }],
    });
  });

  it("keeps an all-day event all-day", async () => {
    const { requests, deps } = graph(() => ({
      status: 201,
      body: { id: "d1", isAllDay: true, start: utc("2026-03-09T00:00:00"), end: utc("2026-03-10T00:00:00") },
    }));
    const created = await outlookActionHandlers.create_event(
      {
        calendarId: "primary",
        event: { start: { date: "2026-03-09", timeZone: "Asia/Tokyo" }, end: { date: "2026-03-10" } },
      },
      deps,
    );
    expect(requests[0].body).toEqual({
      isAllDay: true,
      start: { dateTime: "2026-03-09T00:00:00", timeZone: "Asia/Tokyo" },
      end: { dateTime: "2026-03-10T00:00:00", timeZone: "Asia/Tokyo" },
    });
    expect(created).toMatchObject({ start: { date: "2026-03-09" }, end: { date: "2026-03-10" } });
  });

  it("sends the same instant in UTC when Graph does not know the zone", async () => {
    const { requests, deps } = graph(({ body }) =>
      (body?.start as { timeZone: string }).timeZone === "UTC"
        ? { status: 201, body: meeting }
        : { status: 400, body: { error: { code: "TimeZoneNotSupported", message: "A valid TimeZone is required." } } },
    );
    await outlookActionHandlers.create_event(
      {
        calendarId: "primary",
        event: {
          start: { dateTime: "2026-03-02T10:00:00-05:00", timeZone: "America/Detroit" },
          end: { dateTime: "2026-03-02T11:00:00-05:00", timeZone: "America/Detroit" },
        },
      },
      deps,
    );
    expect(requests).toHaveLength(2);
    expect(requests[1].body?.start).toEqual({ dateTime: "2026-03-02T15:00:00", timeZone: "UTC" });
  });

  it("shows whether a stored event has guests, which decides if a change needs approval", async () => {
    const guest = { emailAddress: { address: "sam@example.com" }, type: "required", status: { response: "none" } };
    const { deps } = graph(({ url }) => ({
      body: { ...meeting, attendees: url.pathname.endsWith("/shared") ? [guest] : [] },
    }));
    const read = (eventId: string) => outlookActionHandlers.get_event({ calendarId: "primary", eventId }, deps);
    expect(await read("shared")).toMatchObject({
      attendees: [{ email: "sam@example.com", responseStatus: "needsAction" }],
    });
    expect(await read("own")).not.toHaveProperty("attendees");
  });

  it("patches only the given fields", async () => {
    const { requests, deps } = graph(() => ({ body: meeting }));
    await outlookActionHandlers.patch_event({ calendarId: "work", eventId: "a/b=", event: { summary: "New" } }, deps);
    expect(requests).toHaveLength(1);
    expect(requests[0].method).toBe("PATCH");
    expect(requests[0].url.pathname).toBe("/v1.0/me/calendars/work/events/a%2Fb%3D");
    expect(requests[0].body).toEqual({ subject: "New" });
  });

  it("never replaces the body of an online meeting, which would drop its join details", async () => {
    const { requests, deps } = graph(() => ({
      body: { ...meeting, isOnlineMeeting: true, body: { contentType: "text", content: "Agenda\r\nJoin: link" } },
    }));
    await expect(
      outlookActionHandlers.patch_event({ calendarId: "primary", eventId: "e1", event: { description: "x" } }, deps),
    ).rejects.toThrow(/online meeting/);
    await outlookActionHandlers.patch_event(
      { calendarId: "primary", eventId: "e1", event: { summary: "New", description: "Agenda\nJoin: link" } },
      deps,
    );
    expect(requests.filter(({ method }) => method === "PATCH").map(({ body }) => body)).toEqual([{ subject: "New" }]);
  });

  it("deletes an event, also when it is already gone", async () => {
    for (const status of [204, 404]) {
      const { requests, deps } = graph(() => ({ status }));
      expect(await outlookActionHandlers.delete_event({ calendarId: "primary", eventId: "e1" }, deps)).toEqual({
        success: true,
      });
      expect(requests[0].method).toBe("DELETE");
    }
  });
});
