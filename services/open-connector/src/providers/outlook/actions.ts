import type { ActionDefinition, JsonSchema } from "../../core/types.ts";

import { s } from "../../core/json-schema.ts";
import { defineProviderAction } from "../../core/provider-definition.ts";
import { mailAttachmentOutput, mailAttachmentsInput } from "../mail-attachments.ts";
import { approvedReplyInput, resolvedReplyOutput } from "../mail-reply.ts";
import {
  outlookCalendarScopes,
  outlookProviderScopes,
  outlookReadScopes,
  outlookSendScopes,
  outlookSettingsReadScopes,
  outlookSettingsWriteScopes,
  outlookWriteScopes,
} from "./scopes.ts";

const service = "outlook";

interface OutlookActionSource {
  name: string;
  description: string;
  requiredScopes: string[];
  providerPermissions: string[];
  inputSchema: JsonSchema;
  outputSchema: JsonSchema;
}

const rawObject = s.record(true, { description: "A generic JSON object returned by Microsoft Graph." });
const nonEmptyString = (description: string): JsonSchema => s.string({ minLength: 1, description });
const stringArray = (description: string): JsonSchema =>
  s.array(nonEmptyString("A string value."), { minItems: 1, description });
const recipient = s.anyOf(
  [
    nonEmptyString("Recipient email address."),
    s.object(
      {
        address: nonEmptyString("Recipient email address."),
        name: s.string({ description: "Recipient display name." }),
      },
      { required: ["address"], description: "Recipient object with optional display name." },
    ),
  ],
  { description: "Recipient email address or recipient object with display name." },
);
const recipientList = (description: string): JsonSchema => s.array(recipient, { description });
const bodyContentType = s.stringEnum(["text", "html"], {
  description: "Preferred Outlook body content type for the response.",
});
const importance = s.stringEnum(["low", "normal", "high"], { description: "Message importance." });
const messageId = nonEmptyString("Outlook message ID.");
const mailFolderId = nonEmptyString("Outlook mail folder ID.");
const nextLink = s.url("Opaque pagination URL returned by a previous Outlook response.");
const outlookUser = s.looseObject(
  {
    id: nonEmptyString("Unique identifier for the current account."),
    displayName: s.string({ description: "Display name of the current account." }),
    mail: s.nullableString("Primary SMTP address for the current account."),
    userPrincipalName: s.string({ description: "User principal name for the current account." }),
  },
  { description: "Current Outlook account profile." },
);
const outlookMessage = s.looseObject(
  {
    id: nonEmptyString("Message ID."),
    subject: s.string({ description: "Message subject." }),
    bodyPreview: s.string({ description: "Preview snippet of the message body." }),
    importance: s.string({ description: "Message importance." }),
    isRead: s.boolean({ description: "Whether the message is marked as read." }),
    isDraft: s.boolean({ description: "Whether the message is a draft." }),
    webLink: s.string({ description: "Web URL for the message in Outlook." }),
    body: rawObject,
    sender: rawObject,
    from: rawObject,
    toRecipients: s.array(rawObject, { description: "Primary recipients." }),
    ccRecipients: s.array(rawObject, { description: "Cc recipients." }),
    bccRecipients: s.array(rawObject, { description: "Bcc recipients." }),
    replyTo: s.array(rawObject, { description: "Reply-to recipients." }),
    flag: rawObject,
  },
  { description: "Outlook message resource." },
);
const mailFolder = s.looseObject(
  {
    id: nonEmptyString("Mail folder ID."),
    displayName: nonEmptyString("Display name for the mail folder."),
    parentFolderId: s.string({ description: "Parent mail folder ID." }),
    childFolderCount: s.integer({ description: "Number of child folders." }),
    unreadItemCount: s.integer({ description: "Unread item count." }),
    totalItemCount: s.integer({ description: "Total item count." }),
    isHidden: s.boolean({ description: "Whether the folder is hidden." }),
  },
  { description: "Outlook mail folder resource." },
);
const mailboxSettings = s.looseObject(
  {
    automaticRepliesSetting: rawObject,
    timeZone: s.string({ description: "Preferred mailbox time zone." }),
    language: rawObject,
    workingHours: rawObject,
    userPurpose: rawObject,
    dateFormat: s.string({ description: "Preferred date format." }),
    timeFormat: s.string({ description: "Preferred time format." }),
    delegateMeetingMessageDeliveryOptions: s.string({ description: "Delegate meeting-message delivery behavior." }),
  },
  { description: "Mailbox settings for the current Outlook account." },
);
const success = s.object(
  {
    success: s.literal(true, { description: "Whether the Outlook operation completed successfully." }),
  },
  { required: ["success"], description: "Successful Outlook mutation acknowledgement." },
);

function input(properties: Record<string, JsonSchema>, required: string[] = []): JsonSchema {
  return s.actionInput(properties, required, "Outlook action input.");
}

const messageWriteFields = {
  subject: s.string({ description: "Subject line for the message." }),
  body: s.string({ description: "Body content for the message." }),
  isHtml: s.boolean({ description: "Whether the message body is already HTML content." }),
  toRecipients: recipientList("Primary recipients for the message."),
  ccRecipients: recipientList("Cc recipients for the message."),
  bccRecipients: recipientList("Bcc recipients for the message."),
  replyTo: recipientList("Reply-to recipients for the message."),
  importance,
  categories: stringArray("Categories for the message."),
};
const listMessagesOutput = s.object(
  {
    messages: s.array(outlookMessage, { description: "Messages returned by Outlook." }),
    nextLink: s.nullableString("Pagination URL for the next page, or null when there is no next page."),
  },
  { required: ["messages", "nextLink"], description: "Outlook message list response." },
);
const listFoldersOutput = s.object(
  {
    mailFolders: s.array(mailFolder, { description: "Root-level mail folders returned by Outlook." }),
    nextLink: s.nullableString("Pagination URL for the next page, or null when there is no next page."),
  },
  { required: ["mailFolders", "nextLink"], description: "Outlook mail folder list response." },
);
// Calendar shapes match googlecalendar/actions.ts, so a caller can treat both calendars alike.
const rfc3339 = s.string({ format: "date-time", description: "RFC 3339 timestamp with an offset or Z." });
const calendarId = nonEmptyString("Outlook calendar ID, or primary for the default calendar.");
const eventId = nonEmptyString("Outlook event ID.");
const eventDateTime = s.object(
  {
    date: s.date("All-day event date in YYYY-MM-DD format. The end date is exclusive."),
    dateTime: rfc3339,
    timeZone: nonEmptyString("IANA time zone of the event time."),
  },
  { description: "Event date (all-day) or date-time." },
);
const attendee = s.object(
  {
    email: nonEmptyString("Attendee email address."),
    displayName: s.string({ description: "Attendee display name." }),
    optional: s.boolean({ description: "Whether attendance is optional." }),
    resource: s.boolean({ description: "Whether the attendee represents a resource." }),
    responseStatus: s.string({ description: "Attendee response status. Ignored when writing." }),
  },
  { required: ["email"], description: "Event attendee." },
);
const eventWriteFields = {
  summary: s.string({ description: "Event title." }),
  description: s.string({ description: "Event description as plain text." }),
  location: s.string({ description: "Event location." }),
  start: eventDateTime,
  end: eventDateTime,
  attendees: s.array(attendee, { description: "Event attendees. Outlook emails them. Replaces the current list." }),
  visibility: s.stringEnum(["default", "public", "private", "confidential"], { description: "Event visibility." }),
  transparency: s.stringEnum(["opaque", "transparent"], { description: "Whether the event blocks time." }),
};
const eventOutputFields = {
  id: eventId,
  status: s.stringEnum(["confirmed", "tentative", "cancelled"], { description: "Event status." }),
  summary: s.string({ description: "Event title." }),
  description: s.string({ description: "Event description as plain text." }),
  location: s.string({ description: "Event location." }),
  htmlLink: s.string({ description: "Outlook web URL." }),
  created: s.string({ description: "Creation timestamp." }),
  updated: s.string({ description: "Update timestamp." }),
  start: eventDateTime,
  end: eventDateTime,
  organizer: rawObject,
  attendees: s.array(attendee, { description: "Event attendees." }),
  recurringEventId: s.string({ description: "Series ID when the event is an occurrence of a recurring event." }),
  originalStartTime: eventDateTime,
  iCalUID: s.string({ description: "iCalendar UID." }),
  visibility: s.string({ description: "Event visibility." }),
  transparency: s.string({ description: "Whether the event blocks time." }),
  conferenceData: rawObject,
};
const eventOutput = s.looseObject(eventOutputFields, { required: ["id", "status"], description: "Outlook event." });
const actions: OutlookActionSource[] = [
  action(
    "get_profile",
    "Get the current Outlook account profile from Microsoft Graph so you can identify the connected mailbox.",
    outlookReadScopes,
    [outlookProviderScopes.userRead],
    input({}),
    outlookUser,
  ),
  action(
    "list_mail_folders",
    "List the root-level Outlook mail folders for the connected mailbox, with optional hidden folders and field selection.",
    outlookReadScopes,
    [outlookProviderScopes.mailReadWrite],
    input({
      nextLink,
      includeHiddenFolders: s.boolean({ description: "Whether to include hidden mail folders." }),
      top: s.integer({ minimum: 1, maximum: 1000, description: "Maximum number of mail folders to return." }),
      select: stringArray("Mail folder fields to request from Microsoft Graph."),
    }),
    listFoldersOutput,
  ),
  action(
    "list_messages",
    "List Outlook messages from the mailbox or from a specific mail folder, with support for full-text search, OData filters, sorting, field selection, and pagination.",
    outlookReadScopes,
    [outlookProviderScopes.mailReadWrite],
    input({
      mailFolderId,
      top: s.integer({ minimum: 1, maximum: 1000, description: "Maximum number of messages to return." }),
      search: s.string({
        minLength: 1,
        description: "Full-text search across sender, recipients, subject and body. Cannot be used with filter or orderby.",
      }),
      filter: s.string({ description: "OData filter expression for the messages query." }),
      orderby: s.string({ description: "OData orderby expression for the messages query." }),
      select: stringArray("Message fields to request from Microsoft Graph."),
      nextLink,
      bodyContentType,
    }),
    listMessagesOutput,
  ),
  action(
    "get_message",
    "Get a single Outlook message by message ID, including message metadata and optional body formatting.",
    outlookReadScopes,
    [outlookProviderScopes.mailReadWrite],
    input({ messageId, select: stringArray("Message fields to request from Microsoft Graph."), bodyContentType }, [
      "messageId",
    ]),
    outlookMessage,
  ),
  action(
    "list_attachments",
    "List the attachments of an Outlook message, without their content.",
    outlookReadScopes,
    [outlookProviderScopes.mailReadWrite],
    input({ messageId }, ["messageId"]),
    s.object(
      {
        attachments: s.array(
          s.object(
            {
              attachmentId: nonEmptyString("Attachment ID for get_attachment."),
              filename: s.string({ description: "File name." }),
              contentType: s.string({ description: "MIME type." }),
              size: s.integer({ description: "Size in bytes as Outlook stores it, slightly over the file's own size." }),
              isInline: s.boolean({ description: "Whether the file is shown inside the message body." }),
              downloadable: s.boolean({ description: "False for cloud links and attached Outlook items." }),
            },
            {
              required: ["attachmentId", "filename", "contentType", "size", "isInline", "downloadable"],
              description: "An attachment.",
            },
          ),
          { description: "Attachments of the message." },
        ),
      },
      { required: ["attachments"], description: "Outlook attachment list." },
    ),
  ),
  action(
    "get_attachment",
    "Download one file attached to an Outlook message, up to 25 MB.",
    outlookReadScopes,
    [outlookProviderScopes.mailReadWrite],
    input({ messageId, attachmentId: nonEmptyString("attachmentId from list_attachments.") }, [
      "messageId",
      "attachmentId",
    ]),
    mailAttachmentOutput,
  ),
  action(
    "move_message",
    "Move an Outlook message to another folder, such as archive, inbox or deleteditems. The moved message gets a new id, which is returned.",
    outlookWriteScopes,
    [outlookProviderScopes.mailReadWrite],
    input(
      {
        messageId,
        destinationFolderId: nonEmptyString("Destination mail folder ID or well-known name (archive, inbox, deleteditems, junkemail)."),
      },
      ["messageId", "destinationFolderId"],
    ),
    s.object(
      {
        id: nonEmptyString("New message ID after the move."),
        parentFolderId: s.string({ description: "ID of the folder that now holds the message." }),
      },
      { required: ["id"], description: "Moved Outlook message." },
    ),
  ),
  action(
    "set_message_state",
    "Mark an Outlook message read or unread, or set or clear its flag.",
    outlookWriteScopes,
    [outlookProviderScopes.mailReadWrite],
    input(
      {
        messageId,
        read: s.boolean({ description: "True marks the message read, false marks it unread." }),
        flagged: s.boolean({ description: "True flags the message, false clears the flag." }),
      },
      ["messageId"],
    ),
    s.object(
      {
        id: messageId,
        read: s.boolean({ description: "Read state that was set." }),
        flagged: s.boolean({ description: "Flag state that was set." }),
      },
      { required: ["id"], description: "Updated Outlook message state." },
    ),
  ),
  action(
    "create_draft",
    "Create a new Outlook draft message with subject, body, recipients, and other writable message properties.",
    outlookWriteScopes,
    [outlookProviderScopes.mailReadWrite],
    input(messageWriteFields, ["subject", "body"]),
    outlookMessage,
  ),
  action(
    "update_draft",
    "Update an existing Outlook draft message before sending.",
    outlookWriteScopes,
    [outlookProviderScopes.mailReadWrite],
    input({ messageId, ...messageWriteFields }, ["messageId"]),
    outlookMessage,
  ),
  action(
    "send_draft",
    "Send an existing Outlook draft message by message ID.",
    outlookSendScopes,
    [outlookProviderScopes.mailSend],
    input({ messageId }, ["messageId"]),
    success,
  ),
  action(
    "send_email",
    "Send a new Outlook email in a single operation, without creating a standalone draft first.",
    outlookSendScopes,
    [outlookProviderScopes.mailSend],
    input(
      {
        ...messageWriteFields,
        attachments: mailAttachmentsInput,
        saveToSentItems: s.boolean({ description: "Whether to save the sent message in Sent Items." }),
      },
      ["subject", "body"],
    ),
    success,
  ),
  action(
    "resolve_reply",
    "Show who reply_email would go to, without sending it.",
    outlookReadScopes,
    [outlookProviderScopes.mailReadWrite],
    input(
      {
        messageId,
        toRecipients: recipientList("As in reply_email."),
        ccRecipients: recipientList("As in reply_email."),
        bccRecipients: recipientList("As in reply_email."),
      },
      ["messageId"],
    ),
    resolvedReplyOutput,
  ),
  action(
    "reply_email",
    "Reply to an existing Outlook message with either a comment or a replacement body, and optionally add more recipients to the reply.",
    // The reply is made as a draft, so that its recipients are exactly the approved ones.
    [...outlookSendScopes, ...outlookWriteScopes],
    [outlookProviderScopes.mailSend, outlookProviderScopes.mailReadWrite],
    input(
      {
        messageId,
        comment: s.string({ description: "Comment to include with the reply." }),
        body: s.string({ description: "Reply body content." }),
        isHtml: s.boolean({ description: "Whether the reply body is already HTML content." }),
        toRecipients: recipientList("Additional primary recipients for the reply."),
        ccRecipients: recipientList("Additional Cc recipients for the reply."),
        bccRecipients: recipientList("Additional Bcc recipients for the reply."),
        attachments: mailAttachmentsInput,
        approvedReply: approvedReplyInput,
      },
      ["messageId"],
    ),
    success,
  ),
  action(
    "get_mailbox_settings",
    "Get the current Outlook mailbox settings, including automatic replies, locale, time zone, and working hours.",
    outlookSettingsReadScopes,
    [outlookProviderScopes.mailboxSettingsReadWrite],
    input({}),
    mailboxSettings,
  ),
  action(
    "update_mailbox_settings",
    "Update Outlook mailbox settings such as automatic replies, locale, time zone, working hours, and date or time formatting.",
    outlookSettingsWriteScopes,
    [outlookProviderScopes.mailboxSettingsReadWrite],
    input({
      automaticRepliesSetting: rawObject,
      dateFormat: s.string({ description: "Updated date format." }),
      delegateMeetingMessageDeliveryOptions: s.stringEnum(
        ["sendToDelegateAndInformationToPrincipal", "sendToDelegateAndPrincipal", "sendToDelegateOnly"],
        { description: "Updated delegate meeting-message delivery behavior." },
      ),
      language: rawObject,
      timeFormat: s.string({ description: "Updated time format." }),
      timeZone: s.string({ description: "Updated mailbox time zone." }),
      workingHours: rawObject,
    }),
    mailboxSettings,
  ),
  action(
    "list_events_all_calendars",
    "List Outlook events in a date range across all calendars. Recurring events come back as their occurrences in the range.",
    outlookCalendarScopes,
    [outlookProviderScopes.calendarsReadWrite],
    input(
      {
        calendarIds: s.array(calendarId, { minItems: 1, description: "Calendars to query. Omit for all calendars." }),
        timeMin: rfc3339,
        timeMax: rfc3339,
        timeZone: s.string({ description: "IANA time zone for the returned times. Default UTC." }),
        singleEvents: s.literal(true, { description: "Recurring events are always expanded." }),
        maxResultsPerCalendar: s.integer({
          minimum: 1,
          maximum: 1000,
          description: "Maximum events per calendar. Default 250.",
        }),
      },
      ["timeMin", "timeMax"],
    ),
    s.object(
      {
        events: s.array(s.looseObject({ ...eventOutputFields, sourceCalendar: rawObject }), {
          description: "Aggregated events, by start.",
        }),
        summaryView: s.array(rawObject, { description: "Short form of each event." }),
        calendarsQueried: s.array(rawObject, { description: "Calendars that were queried." }),
        errorsByCalendar: s.record(rawObject, { description: "Errors keyed by calendar ID." }),
      },
      {
        required: ["events", "summaryView", "calendarsQueried", "errorsByCalendar"],
        description: "Aggregated calendar events.",
      },
    ),
  ),
  action(
    "get_event",
    "Get one Outlook calendar event, including its attendees.",
    outlookCalendarScopes,
    [outlookProviderScopes.calendarsReadWrite],
    input({ calendarId, eventId }, ["calendarId", "eventId"]),
    eventOutput,
  ),
  action(
    "create_event",
    "Create an Outlook calendar event. When it has attendees, Outlook emails them an invitation.",
    outlookCalendarScopes,
    [outlookProviderScopes.calendarsReadWrite],
    input(
      {
        calendarId,
        event: s.object(eventWriteFields, { required: ["start", "end"], description: "Event creation payload." }),
      },
      ["calendarId", "event"],
    ),
    eventOutput,
  ),
  action(
    "patch_event",
    "Change fields of an Outlook calendar event; omitted fields stay as they are. When the event has attendees, Outlook can email them an update.",
    outlookCalendarScopes,
    [outlookProviderScopes.calendarsReadWrite],
    input(
      {
        calendarId,
        eventId,
        event: s.object(eventWriteFields, { description: "Fields to change. Give start and end together." }),
      },
      ["calendarId", "eventId", "event"],
    ),
    eventOutput,
  ),
  action(
    "delete_event",
    "Delete an Outlook calendar event. When it is a meeting you organize, Outlook emails the attendees a cancellation.",
    outlookCalendarScopes,
    [outlookProviderScopes.calendarsReadWrite],
    input({ calendarId, eventId }, ["calendarId", "eventId"]),
    success,
  ),
];

export const outlookActions: ActionDefinition[] = actions.map((item) => defineProviderAction(service, item));

function action(
  name: string,
  description: string,
  requiredScopes: string[],
  providerPermissions: string[],
  inputSchema: JsonSchema,
  outputSchema: JsonSchema,
): OutlookActionSource {
  return { name, description, requiredScopes, providerPermissions, inputSchema, outputSchema };
}
