import type { OAuthProviderContext } from "../provider-runtime.ts";

import {
  compactObject,
  optionalRawString,
  optionalRecord,
  optionalString,
  pickOptionalInteger,
  requiredRecord,
  requiredString,
} from "../../core/cast.ts";
import { ProviderRequestError } from "../provider-runtime.ts";
import { outlookJsonRequest, outlookRequest } from "./runtime-shared.ts";
import { outlookProviderScopes } from "./scopes.ts";

type JsonRecord = Record<string, unknown>;
type CalendarDeps = Pick<OAuthProviderContext, "accessToken" | "fetcher">;
type CalendarActionHandler = (input: JsonRecord, deps: CalendarDeps) => Promise<unknown>;

interface GraphPage {
  value?: unknown[];
  "@odata.nextLink"?: unknown;
}

interface GraphDateTime {
  dateTime: string;
  timeZone: string;
}

interface QueriedCalendar {
  calendarId: string;
  summary: string;
  primary?: boolean;
  accessRole?: string;
}

/**
 * Graph is always asked for UTC. Its own time zone list mixes Windows names with part of the IANA
 * list, so conversion to the caller's IANA zone happens here.
 */
const calendarHeaders = { Prefer: 'outlook.timezone="UTC", outlook.body-content-type="text"' };
const primaryCalendarId = "primary";

const responseStatusByGraphResponse: Record<string, string> = {
  organizer: "accepted",
  accepted: "accepted",
  tentativelyAccepted: "tentative",
  declined: "declined",
};
const sensitivityByVisibility: Record<string, string> = {
  default: "normal",
  public: "normal",
  private: "private",
  confidential: "confidential",
};
const visibilityBySensitivity: Record<string, string> = { normal: "default", personal: "private" };

/**
 * Outlook calendar actions. Inputs and outputs follow the googlecalendar actions of the same name.
 */
export const outlookCalendarActionHandlers: Record<string, CalendarActionHandler> = {
  list_events_all_calendars(input, deps) {
    return listEventsAllCalendars(input, deps);
  },
  get_event(input, deps) {
    return withCalendarPermission(deps, () => getEvent(input, deps));
  },
  create_event(input, deps) {
    return withCalendarPermission(deps, () => createEvent(input, deps));
  },
  patch_event(input, deps) {
    return withCalendarPermission(deps, () => patchEvent(input, deps));
  },
  delete_event(input, deps) {
    return withCalendarPermission(deps, () => deleteEvent(input, deps));
  },
};

async function listEventsAllCalendars(input: JsonRecord, deps: CalendarDeps): Promise<unknown> {
  const startMs = parseInstant(input.timeMin, "timeMin");
  const endMs = parseInstant(input.timeMax, "timeMax");
  if (endMs <= startMs) {
    throw new ProviderRequestError(400, "timeMax must be after timeMin");
  }
  if (input.singleEvents === false) {
    throw new ProviderRequestError(400, "Outlook always returns recurring events as occurrences");
  }
  const timeZone = resolveTimeZone(input.timeZone);
  const limit = pickOptionalInteger(input, "maxResultsPerCalendar") ?? 250;
  const requestedIds = Array.isArray(input.calendarIds) ? input.calendarIds.filter(isNonEmptyString) : [];
  const calendars: QueriedCalendar[] =
    requestedIds.length > 0
      ? [...new Set(requestedIds)].map((calendarId) => ({ calendarId, summary: calendarId }))
      : await withCalendarPermission(deps, () => listCalendars(deps));

  const events: Array<JsonRecord & { sourceCalendar: Partial<QueriedCalendar> }> = [];
  const errorsByCalendar: Record<string, { code: string; message: string }> = {};
  let firstError: unknown;
  for (const calendar of calendars) {
    try {
      const items = await withCalendarPermission(deps, () =>
        collectPages(
          `${calendarPath(calendar.calendarId)}/calendarView`,
          {
            startDateTime: new Date(startMs).toISOString(),
            endDateTime: new Date(endMs).toISOString(),
            $top: String(limit),
          },
          limit,
          deps,
        ),
      );
      const sourceCalendar = compactObject({ ...calendar });
      events.push(...items.map((item) => ({ ...toEvent(item, timeZone), sourceCalendar })));
    } catch (error) {
      if (isMissingPermission(error)) {
        throw error;
      }
      firstError ??= error;
      errorsByCalendar[calendar.calendarId] = describeCalendarError(error);
    }
  }
  if (calendars.length > 0 && Object.keys(errorsByCalendar).length === calendars.length) {
    throw firstError;
  }

  events.sort(compareEvents);
  return {
    events,
    summaryView: events.map(toSummaryItem),
    calendarsQueried: calendars.map((calendar) => compactObject({ ...calendar })),
    errorsByCalendar,
  };
}

async function getEvent(input: JsonRecord, deps: CalendarDeps): Promise<unknown> {
  return toEvent(await outlookJsonRequest<JsonRecord>(eventPath(input), { ...deps, headers: calendarHeaders }), "UTC");
}

async function createEvent(input: JsonRecord, deps: CalendarDeps): Promise<unknown> {
  const event = readEventInput(input);
  if (!event.start || !event.end) {
    throw new ProviderRequestError(400, "event.start and event.end are required");
  }
  return writeEvent(`${calendarPath(requireId(input, "calendarId"))}/events`, "POST", event, deps);
}

async function patchEvent(input: JsonRecord, deps: CalendarDeps): Promise<unknown> {
  const event = readEventInput(input);
  if (Object.keys(compactObject(event)).length === 0) {
    throw new ProviderRequestError(400, "event has no fields to change");
  }
  const path = eventPath(input);

  if (event.description !== undefined) {
    const current = await outlookJsonRequest<JsonRecord>(path, { ...deps, headers: calendarHeaders });
    if (normalizeText(event.description) === normalizeText(optionalRecord(current.body)?.content)) {
      // Unchanged text is not sent back: that would flatten a formatted body.
      delete event.description;
      if (Object.keys(compactObject(event)).length === 0) {
        return toEvent(current, "UTC");
      }
    } else if (current.isOnlineMeeting === true) {
      // The join details live in the body. Replacing the body turns the online meeting off.
      throw new ProviderRequestError(400, "The description of an online meeting can only be changed in Outlook.");
    }
  }

  return writeEvent(path, "PATCH", event, deps);
}

async function deleteEvent(input: JsonRecord, deps: CalendarDeps): Promise<unknown> {
  try {
    await outlookRequest(eventPath(input), { ...deps, method: "DELETE" });
  } catch (error) {
    // Already gone, same answer as googlecalendar.
    if (!(error instanceof ProviderRequestError && error.status === 404)) {
      throw error;
    }
  }
  return { success: true };
}

async function writeEvent(
  path: string,
  method: "POST" | "PATCH",
  event: JsonRecord,
  deps: CalendarDeps,
): Promise<unknown> {
  const send = (forceUtc: boolean): Promise<JsonRecord> =>
    outlookJsonRequest<JsonRecord>(path, {
      ...deps,
      method,
      headers: calendarHeaders,
      body: toGraphEvent(event, forceUtc),
    });
  const responseZone = resolveTimeZone(optionalRecord(event.start)?.timeZone);

  let saved: JsonRecord;
  try {
    saved = await send(false);
  } catch (error) {
    // Graph does not know every IANA zone (America/Detroit is not on its list). A 400 saved nothing,
    // so the same instant can be sent again in UTC.
    const unknownZone =
      event.start !== undefined &&
      responseZone !== "UTC" &&
      error instanceof ProviderRequestError &&
      error.status === 400 &&
      /time\s?zone/i.test(error.message);
    if (!unknownZone) {
      throw error;
    }
    saved = await send(true);
  }
  return toEvent(saved, responseZone);
}

/**
 * Turn "this connection has no calendar permission" into the reconnect error (`authorization_failed`).
 * Graph uses the same 403 for one calendar that is read-only, so a 403 is checked against the
 * calendar list: when that is refused too, the permission itself is missing. Otherwise it is a plain
 * refusal, since callers read 401 and 403 as "reconnect" and reconnecting would not help.
 */
async function withCalendarPermission<T>(deps: CalendarDeps, run: () => Promise<T>): Promise<T> {
  try {
    return await run();
  } catch (error) {
    if (!(error instanceof ProviderRequestError)) {
      throw error;
    }
    if (error.status === 401 || (error.status === 403 && (await isCalendarListRefused(deps)))) {
      throw new ProviderRequestError(
        error.status,
        "Outlook calendar access is not allowed for this connection. Reconnect Outlook to use its calendar.",
        { reason: "missing_permission", permission: outlookProviderScopes.calendarsReadWrite },
      );
    }
    if (error.status === 403) {
      throw new ProviderRequestError(400, `Outlook does not allow this on that calendar: ${error.message}`, {
        reason: "forbidden",
      });
    }
    throw error;
  }
}

async function isCalendarListRefused(deps: CalendarDeps): Promise<boolean> {
  try {
    await outlookRequest("me/calendars", { ...deps, query: { $top: "1", $select: "id" } });
    return false;
  } catch (error) {
    return error instanceof ProviderRequestError && (error.status === 401 || error.status === 403);
  }
}

function isMissingPermission(error: unknown): boolean {
  return errorReason(error) === "missing_permission";
}

function errorReason(error: unknown): unknown {
  return error instanceof ProviderRequestError ? optionalRecord(error.details)?.reason : undefined;
}

async function listCalendars(deps: CalendarDeps): Promise<QueriedCalendar[]> {
  const items = await collectPages("me/calendars", { $top: "100" }, Number.POSITIVE_INFINITY, deps);
  return items.map((item) => {
    const calendarId = requiredString(item.id, "calendar id", badGateway);
    return {
      calendarId,
      summary: optionalString(item.name) ?? calendarId,
      primary: item.isDefaultCalendar === true ? true : undefined,
      accessRole: toAccessRole(item),
    };
  });
}

function toAccessRole(calendar: JsonRecord): string {
  if (calendar.isDefaultCalendar === true || calendar.canShare === true) {
    return "owner";
  }
  return calendar.canEdit === true ? "writer" : "reader";
}

async function collectPages(
  path: string,
  query: Record<string, string>,
  limit: number,
  deps: CalendarDeps,
): Promise<JsonRecord[]> {
  const items: JsonRecord[] = [];
  let next: string | undefined = path;
  while (next && items.length < limit) {
    const page: GraphPage = await outlookJsonRequest<GraphPage>(next, {
      ...deps,
      query: next === path ? query : undefined,
      headers: calendarHeaders,
      absoluteUrlPolicy: "calendar",
    });
    if (!Array.isArray(page.value)) {
      throw new ProviderRequestError(502, "Outlook returned a calendar response without a list");
    }
    items.push(...page.value.map((item) => requiredRecord(item, "calendar item", badGateway)));
    next = optionalString(page["@odata.nextLink"]);
  }
  return items.slice(0, limit);
}

function readEventInput(input: JsonRecord): JsonRecord {
  const event = { ...requiredRecord(input.event, "event", badRequest) };
  if ((event.start === undefined) !== (event.end === undefined)) {
    throw new ProviderRequestError(400, "event.start and event.end must be given together");
  }
  return event;
}

function toGraphEvent(event: JsonRecord, forceUtc: boolean): JsonRecord {
  const visibility = optionalString(event.visibility);
  const transparency = optionalString(event.transparency);
  return compactObject({
    subject: optionalRawString(event.summary),
    body: typeof event.description === "string" ? { contentType: "text", content: event.description } : undefined,
    location: typeof event.location === "string" ? { displayName: event.location } : undefined,
    ...(event.start === undefined ? {} : toGraphTimes(event, forceUtc)),
    attendees: Array.isArray(event.attendees) ? event.attendees.map(toGraphAttendee) : undefined,
    sensitivity: visibility ? sensitivityByVisibility[visibility] : undefined,
    showAs: transparency ? (transparency === "transparent" ? "free" : "busy") : undefined,
  });
}

function toGraphTimes(event: JsonRecord, forceUtc: boolean): JsonRecord {
  const start = requiredRecord(event.start, "event.start", badRequest);
  const end = requiredRecord(event.end, "event.end", badRequest);
  const isAllDay = start.date !== undefined;
  for (const time of [start, end]) {
    if ((time.date !== undefined) !== isAllDay || (time.dateTime !== undefined) === isAllDay) {
      throw new ProviderRequestError(400, "event.start and event.end must both use date, or both use dateTime");
    }
  }

  const startZone = resolveTimeZone(start.timeZone);
  const endZone = isAllDay || end.timeZone === undefined ? startZone : resolveTimeZone(end.timeZone);
  const convert = (time: JsonRecord, field: string, zone: string): GraphDateTime => {
    const timeZone = forceUtc ? "UTC" : zone;
    if (isAllDay) {
      const date = optionalString(time.date) ?? "";
      if (!/^\d{4}-\d{2}-\d{2}$/.test(date)) {
        throw new ProviderRequestError(400, `${field}.date must be YYYY-MM-DD`);
      }
      return { dateTime: `${date}T00:00:00`, timeZone };
    }
    return { dateTime: toLocalDateTime(parseInstant(time.dateTime, `${field}.dateTime`), timeZone), timeZone };
  };
  return { isAllDay, start: convert(start, "event.start", startZone), end: convert(end, "event.end", endZone) };
}

function toGraphAttendee(value: unknown): JsonRecord {
  const attendee = requiredRecord(value, "attendee", badRequest);
  return {
    emailAddress: compactObject({
      address: requiredString(attendee.email, "attendee.email", badRequest),
      name: optionalString(attendee.displayName),
    }),
    type: attendee.resource === true ? "resource" : attendee.optional === true ? "optional" : "required",
  };
}

function toEvent(event: JsonRecord, timeZone: string): JsonRecord {
  const isAllDay = event.isAllDay === true;
  const organizer = optionalRecord(optionalRecord(event.organizer)?.emailAddress);
  const joinUrl = optionalString(optionalRecord(event.onlineMeeting)?.joinUrl);
  const originalStart = optionalString(event.originalStart);
  const sensitivity = optionalString(event.sensitivity);
  return compactObject({
    id: requiredString(event.id, "event id", badGateway),
    status: event.isCancelled === true ? "cancelled" : event.showAs === "tentative" ? "tentative" : "confirmed",
    summary: optionalString(event.subject),
    description: optionalString(optionalRecord(event.body)?.content),
    location: optionalString(optionalRecord(event.location)?.displayName),
    htmlLink: optionalString(event.webLink),
    created: optionalString(event.createdDateTime),
    updated: optionalString(event.lastModifiedDateTime),
    start: toEventTime(event.start, isAllDay, timeZone),
    end: toEventTime(event.end, isAllDay, timeZone),
    organizer: organizer
      ? compactObject({
          email: optionalString(organizer.address),
          displayName: optionalString(organizer.name),
          self: event.isOrganizer === true ? true : undefined,
        })
      : undefined,
    attendees:
      Array.isArray(event.attendees) && event.attendees.length > 0 ? event.attendees.flatMap(toAttendee) : undefined,
    recurringEventId: optionalString(event.seriesMasterId),
    // Always UTC in Graph, which does not give the calendar day of an all-day occurrence.
    originalStartTime:
      originalStart && !isAllDay
        ? { dateTime: toRfc3339(parseInstant(originalStart, "originalStart"), timeZone), timeZone }
        : undefined,
    iCalUID: optionalString(event.iCalUId),
    visibility: sensitivity ? (visibilityBySensitivity[sensitivity] ?? sensitivity) : undefined,
    transparency: event.showAs === "free" ? "transparent" : "opaque",
    conferenceData: joinUrl ? { entryPoints: [{ entryPointType: "video", uri: joinUrl }] } : undefined,
  });
}

function toEventTime(value: unknown, isAllDay: boolean, timeZone: string): JsonRecord | undefined {
  const time = optionalRecord(value);
  const dateTime = optionalString(time?.dateTime);
  if (!time || !dateTime) {
    return undefined;
  }
  if (time.timeZone !== "UTC") {
    // Not expected, since UTC was asked for. Pass it on with its zone rather than guess an instant.
    return isAllDay ? { date: dateTime.slice(0, 10) } : { dateTime, timeZone: time.timeZone };
  }
  const instant = Date.parse(`${dateTime}Z`);
  if (isAllDay) {
    // An all-day event is a day, not an instant: never shift it to the caller's zone. Rounding to the
    // nearest midnight also covers a day that was converted to UTC from the zone it was made in.
    return { date: new Date(instant + 12 * 60 * 60 * 1000).toISOString().slice(0, 10) };
  }
  return { dateTime: toRfc3339(instant, timeZone), timeZone };
}

function toAttendee(value: unknown): JsonRecord[] {
  const attendee = optionalRecord(value);
  const address = optionalRecord(attendee?.emailAddress);
  const email = optionalString(address?.address);
  if (!attendee || !email) {
    return [];
  }
  const response = optionalString(optionalRecord(attendee.status)?.response) ?? "none";
  return [
    compactObject({
      email,
      displayName: optionalString(address?.name),
      optional: attendee.type === "optional" ? true : undefined,
      resource: attendee.type === "resource" ? true : undefined,
      responseStatus: responseStatusByGraphResponse[response] ?? "needsAction",
    }),
  ];
}

function toSummaryItem(event: JsonRecord & { sourceCalendar: Partial<QueriedCalendar> }): JsonRecord {
  return compactObject({
    calendarId: event.sourceCalendar.calendarId,
    calendarSummary: event.sourceCalendar.summary,
    eventId: event.id,
    summary: event.summary ?? "(untitled)",
    start: event.start,
    end: event.end,
    allDay: optionalRecord(event.start)?.date !== undefined,
    status: event.status,
    htmlLink: event.htmlLink,
  });
}

/** By day in the returned zone, all-day events first, then by instant. */
function compareEvents(left: JsonRecord, right: JsonRecord): number {
  const key = (event: JsonRecord): { day: string; instant: number } => {
    const start = optionalRecord(event.start);
    const dateTime = optionalString(start?.dateTime);
    return {
      day: optionalString(start?.date) ?? dateTime?.slice(0, 10) ?? "9999-12-31",
      instant: dateTime ? Date.parse(dateTime) : 0,
    };
  };
  const a = key(left);
  const b = key(right);
  return a.day.localeCompare(b.day) || a.instant - b.instant || String(left.id).localeCompare(String(right.id));
}

function describeCalendarError(error: unknown): { code: string; message: string } {
  const status = error instanceof ProviderRequestError ? error.status : undefined;
  const code =
    errorReason(error) === "forbidden"
      ? "forbidden"
      : status === 429
        ? "rate_limited"
        : status === 404
          ? "not_found"
          : "provider_error";
  return { code, message: error instanceof Error ? error.message : String(error) };
}

function calendarPath(calendarId: string): string {
  return calendarId === primaryCalendarId ? "me/calendar" : `me/calendars/${encodeURIComponent(calendarId)}`;
}

function eventPath(input: JsonRecord): string {
  return `${calendarPath(requireId(input, "calendarId"))}/events/${encodeURIComponent(requireId(input, "eventId"))}`;
}

function requireId(input: JsonRecord, field: string): string {
  return requiredString(input[field], field, badRequest);
}

function parseInstant(value: unknown, field: string): number {
  const text = optionalString(value) ?? "";
  const instant = Date.parse(text);
  // Without an offset the time would be read in the zone of the machine this runs on.
  if (!/T.*(?:Z|[+-]\d{2}:\d{2})$/i.test(text) || Number.isNaN(instant)) {
    throw new ProviderRequestError(400, `${field} must be an RFC 3339 time with an offset`);
  }
  return instant;
}

function resolveTimeZone(value: unknown): string {
  const timeZone = optionalString(value) ?? "UTC";
  try {
    new Intl.DateTimeFormat("en-US", { timeZone });
  } catch {
    throw new ProviderRequestError(400, "timeZone must be a valid IANA time zone");
  }
  return timeZone;
}

/** Wall-clock time of an instant in a zone, as `YYYY-MM-DDTHH:mm:ss`. */
function toLocalDateTime(instant: number, timeZone: string): string {
  const parts = Object.fromEntries(
    new Intl.DateTimeFormat("en-US", {
      timeZone,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
      hourCycle: "h23",
    })
      .formatToParts(new Date(instant))
      .map((part) => [part.type, part.value]),
  );
  return `${parts.year}-${parts.month}-${parts.day}T${parts.hour}:${parts.minute}:${parts.second}`;
}

function toRfc3339(instant: number, timeZone: string): string {
  const local = toLocalDateTime(instant, timeZone);
  const offsetMinutes = Math.round((Date.parse(`${local}Z`) - instant) / 60_000);
  if (offsetMinutes === 0) {
    return `${local}Z`;
  }
  const size = Math.abs(offsetMinutes);
  const hours = String(Math.floor(size / 60)).padStart(2, "0");
  const minutes = String(size % 60).padStart(2, "0");
  return `${local}${offsetMinutes < 0 ? "-" : "+"}${hours}:${minutes}`;
}

function normalizeText(value: unknown): string {
  return typeof value === "string" ? value.replaceAll("\r\n", "\n").trim() : "";
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.length > 0;
}

function badRequest(message: string): ProviderRequestError {
  return new ProviderRequestError(400, message);
}

function badGateway(message: string): ProviderRequestError {
  return new ProviderRequestError(502, message);
}
