import type { CredentialValidators, ProviderExecutors } from "../../core/types.ts";
import type { ReplyAddress, ResolvedReply } from "../mail-reply.ts";
import type { OAuthProviderContext } from "../provider-runtime.ts";

import { compactObject, requiredRecord } from "../../core/cast.ts";
import { defineOAuthProviderExecutors, ProviderRequestError } from "../provider-runtime.ts";
import { readMailAttachments } from "../mail-attachments.ts";
import { assertApprovedReply, replyAddress, replySubject, replyToDiffers } from "../mail-reply.ts";
import {
  getAttachment,
  graphFile,
  listAttachments,
  sendDraftMessage,
  sendWithFiles,
} from "./runtime-attachments.ts";
import { outlookCalendarActionHandlers } from "./runtime-calendar.ts";
import { outlookJsonRequest, outlookRequest } from "./runtime-shared.ts";

type OutlookRuntimeDeps = OAuthProviderContext;

type OutlookActionHandler = (input: Record<string, unknown>, deps: OutlookRuntimeDeps) => Promise<unknown>;

export const outlookActionHandlers: Record<string, OutlookActionHandler> = {
  get_profile(_input, deps) {
    return getProfile(deps);
  },
  list_mail_folders(input, deps) {
    return listMailFolders(input, deps);
  },
  list_messages(input, deps) {
    return listMessages(input, deps);
  },
  get_message(input, deps) {
    return getMessage(input, deps);
  },
  resolve_reply(input, deps) {
    return resolveReply(input, deps);
  },
  list_attachments(input, deps) {
    return listAttachments(requiredString(input.messageId, "messageId"), deps);
  },
  get_attachment(input, deps) {
    return getAttachment(
      requiredString(input.messageId, "messageId"),
      requiredString(input.attachmentId, "attachmentId"),
      deps,
    );
  },
  move_message(input, deps) {
    return moveMessage(input, deps);
  },
  set_message_state(input, deps) {
    return setMessageState(input, deps);
  },
  create_draft(input, deps) {
    return createDraft(input, deps);
  },
  update_draft(input, deps) {
    return updateDraft(input, deps);
  },
  send_draft(input, deps) {
    return sendDraft(input, deps);
  },
  send_email(input, deps) {
    return sendEmail(input, deps);
  },
  reply_email(input, deps) {
    return replyEmail(input, deps);
  },
  get_mailbox_settings(_input, deps) {
    return getMailboxSettings(deps);
  },
  update_mailbox_settings(input, deps) {
    return updateMailboxSettings(input, deps);
  },
  ...outlookCalendarActionHandlers,
};

export const executors: ProviderExecutors = defineOAuthProviderExecutors("outlook", outlookActionHandlers);

export const credentialValidators: CredentialValidators = {
  async oauth2(input, { fetcher }) {
    const profile = await outlookJsonRequest<{
      id?: unknown;
      displayName?: unknown;
      mail?: unknown;
      userPrincipalName?: unknown;
    }>("me", {
      accessToken: input.accessToken,
      fetcher,
      query: {
        $select: ["id", "displayName", "mail", "userPrincipalName"].join(","),
      },
    });
    const accountId = requiredString(profile.id, "outlook current account id");
    const displayName = typeof profile.displayName === "string" ? profile.displayName : undefined;
    const mail = typeof profile.mail === "string" ? profile.mail : undefined;
    const userPrincipalName = typeof profile.userPrincipalName === "string" ? profile.userPrincipalName : undefined;
    return {
      profile: {
        accountId,
        displayName: mail ?? userPrincipalName ?? displayName ?? accountId,
      },
      metadata: {
        currentAccount: profile,
      },
    };
  },
};

async function getProfile({ accessToken, fetcher }: OutlookRuntimeDeps) {
  return outlookJsonRequest("me", {
    accessToken,
    fetcher,
    query: {
      $select: ["id", "displayName", "mail", "userPrincipalName"].join(","),
    },
  });
}

async function listMailFolders(input: Record<string, unknown>, { accessToken, fetcher }: OutlookRuntimeDeps) {
  const pathOrUrl = typeof input.nextLink === "string" ? input.nextLink : "me/mailFolders";
  const query =
    typeof input.nextLink === "string"
      ? undefined
      : compactObject({
          includeHiddenFolders:
            typeof input.includeHiddenFolders === "boolean" ? String(input.includeHiddenFolders) : undefined,
          $top: typeof input.top === "number" ? String(input.top) : undefined,
          $select: Array.isArray(input.select) ? input.select.join(",") : undefined,
        });

  const payload = await outlookJsonRequest<{
    value?: unknown[];
    "@odata.nextLink"?: unknown;
  }>(pathOrUrl, {
    accessToken,
    fetcher,
    query,
    absoluteUrlPolicy: "mailFolders",
  });

  return {
    mailFolders: Array.isArray(payload.value) ? payload.value : [],
    nextLink: typeof payload["@odata.nextLink"] === "string" ? payload["@odata.nextLink"] : null,
  };
}

async function listMessages(input: Record<string, unknown>, { accessToken, fetcher }: OutlookRuntimeDeps) {
  const pathOrUrl =
    typeof input.nextLink === "string"
      ? input.nextLink
      : typeof input.mailFolderId === "string"
        ? `me/mailFolders/${encodeURIComponent(input.mailFolderId)}/messages`
        : "me/messages";
  const search = typeof input.search === "string" ? input.search.trim() : "";
  if (search && (typeof input.filter === "string" || typeof input.orderby === "string")) {
    // Microsoft Graph rejects $search combined with $filter or $orderby on messages.
    throw new ProviderRequestError(400, "search cannot be combined with filter or orderby");
  }
  const query =
    typeof input.nextLink === "string"
      ? undefined
      : compactObject({
          $search: search ? `"${search.replaceAll("\\", "\\\\").replaceAll('"', '\\"')}"` : undefined,
          $top: typeof input.top === "number" ? String(input.top) : undefined,
          $filter: typeof input.filter === "string" ? input.filter : undefined,
          $orderby: typeof input.orderby === "string" ? input.orderby : undefined,
          $select: Array.isArray(input.select) ? input.select.join(",") : undefined,
        });
  const headers =
    input.bodyContentType === "text" || input.bodyContentType === "html"
      ? {
          Prefer: `outlook.body-content-type="${input.bodyContentType}"`,
        }
      : undefined;

  const payload = await outlookJsonRequest<{
    value?: unknown[];
    "@odata.nextLink"?: unknown;
  }>(pathOrUrl, {
    accessToken,
    fetcher,
    query,
    headers,
  });

  return {
    messages: Array.isArray(payload.value) ? payload.value : [],
    nextLink: typeof payload["@odata.nextLink"] === "string" ? payload["@odata.nextLink"] : null,
  };
}

async function getMessage(input: Record<string, unknown>, { accessToken, fetcher }: OutlookRuntimeDeps) {
  const query = compactObject({
    $select: Array.isArray(input.select) ? input.select.join(",") : undefined,
  });
  const headers =
    input.bodyContentType === "text" || input.bodyContentType === "html"
      ? {
          Prefer: `outlook.body-content-type="${input.bodyContentType}"`,
        }
      : undefined;

  return outlookJsonRequest(`me/messages/${encodeURIComponent(String(input.messageId))}`, {
    accessToken,
    fetcher,
    query,
    headers,
  });
}

async function moveMessage(input: Record<string, unknown>, { accessToken, fetcher }: OutlookRuntimeDeps) {
  const messageId = requiredString(input.messageId, "messageId");
  const destinationId = requiredString(input.destinationFolderId, "destinationFolderId");
  // Graph returns the moved message as a new resource with a new id.
  const moved = await outlookJsonRequest<{ id?: unknown; parentFolderId?: unknown }>(
    `me/messages/${encodeURIComponent(messageId)}/move`,
    { accessToken, fetcher, body: { destinationId } },
  );

  return compactObject({
    id: requiredString(moved.id, "moved message id"),
    parentFolderId: typeof moved.parentFolderId === "string" ? moved.parentFolderId : undefined,
  });
}

async function setMessageState(input: Record<string, unknown>, { accessToken, fetcher }: OutlookRuntimeDeps) {
  const messageId = requiredString(input.messageId, "messageId");
  const read = typeof input.read === "boolean" ? input.read : undefined;
  const flagged = typeof input.flagged === "boolean" ? input.flagged : undefined;
  if (read === undefined && flagged === undefined) {
    throw new ProviderRequestError(400, "read or flagged is required");
  }

  await outlookRequest(`me/messages/${encodeURIComponent(messageId)}`, {
    accessToken,
    fetcher,
    method: "PATCH",
    body: compactObject({
      isRead: read,
      flag: flagged === undefined ? undefined : { flagStatus: flagged ? "flagged" : "notFlagged" },
    }),
  });

  return compactObject({ id: messageId, read, flagged });
}

async function createDraft(input: Record<string, unknown>, { accessToken, fetcher }: OutlookRuntimeDeps) {
  return outlookJsonRequest("me/messages", {
    accessToken,
    fetcher,
    body: buildMessageWritePayload(input, {
      requireSubject: true,
      requireBody: true,
    }),
  });
}

async function updateDraft(input: Record<string, unknown>, { accessToken, fetcher }: OutlookRuntimeDeps) {
  return outlookJsonRequest(`me/messages/${encodeURIComponent(String(input.messageId))}`, {
    accessToken,
    fetcher,
    method: "PATCH",
    body: buildMessageWritePayload(input, {
      requireSubject: false,
      requireBody: false,
    }),
  });
}

async function sendDraft(input: Record<string, unknown>, { accessToken, fetcher }: OutlookRuntimeDeps) {
  await outlookRequest(`me/messages/${encodeURIComponent(String(input.messageId))}/send`, {
    accessToken,
    fetcher,
    method: "POST",
  });

  return { success: true };
}

async function sendEmail(input: Record<string, unknown>, deps: OutlookRuntimeDeps) {
  const files = readMailAttachments(input.attachments);
  const message = buildMessageWritePayload(input, {
    requireSubject: true,
    requireBody: true,
  });
  await sendWithFiles(
    {
      path: "me/sendMail",
      body: compactObject({
        message: files.length > 0 ? { ...message, attachments: files.map(graphFile) } : message,
        saveToSentItems: input.saveToSentItems === false ? false : undefined,
      }),
      files,
      // A draft that is sent always lands in Sent Items.
      draft: input.saveToSentItems === false ? undefined : { path: "me/messages", body: message },
    },
    deps,
  );

  return { success: true };
}

interface GraphRecipient {
  emailAddress?: { address?: string | null; name?: string | null } | null;
}

/**
 * Who a reply goes to. Graph's rule is Reply-To, or else From, plus the recipients in the call; the
 * send sets this exact list on the draft instead of relying on it.
 */
async function resolveReply(input: Record<string, unknown>, deps: OutlookRuntimeDeps): Promise<ResolvedReply> {
  const messageId = requiredString(input.messageId, "messageId");
  const original = await outlookJsonRequest<{
    subject?: string | null;
    from?: GraphRecipient | null;
    replyTo?: GraphRecipient[] | null;
  }>(`me/messages/${encodeURIComponent(messageId)}`, {
    accessToken: deps.accessToken,
    fetcher: deps.fetcher,
    query: { $select: "subject,from,replyTo" },
  });
  const from = replyAddresses(original.from?.emailAddress?.address ? [original.from] : []);
  const replyTo = replyAddresses(original.replyTo ?? []);
  const to = [...(replyTo.length > 0 ? replyTo : from), ...replyAddresses(normalizeRecipients(input.toRecipients))];
  if (to.length === 0) {
    throw new ProviderRequestError(400, "This message has no address to reply to. Nothing was sent.");
  }
  return {
    to,
    cc: replyAddresses(normalizeRecipients(input.ccRecipients)),
    bcc: replyAddresses(normalizeRecipients(input.bccRecipients)),
    subject: replySubject(original.subject ?? ""),
    inReplyToFrom: from[0] ?? null,
    replyToDiffers: replyToDiffers(replyTo, from),
    messageId,
  };
}

function replyAddresses(recipients: GraphRecipient[] = []): ReplyAddress[] {
  return recipients.map(({ emailAddress }) => replyAddress(emailAddress?.address ?? "", emailAddress?.name));
}

async function replyEmail(input: Record<string, unknown>, deps: OutlookRuntimeDeps) {
  const files = readMailAttachments(input.attachments);
  const reply = await resolveReply(input, deps);
  assertApprovedReply(input.approvedReply, reply);
  const message = buildReplyMessagePayload(input);
  await sendDraftMessage(
    {
      path: `me/messages/${encodeURIComponent(reply.messageId)}/createReply`,
      body: compactObject({
        comment: typeof input.comment === "string" ? input.comment : undefined,
        message: Object.keys(message).length > 0 ? message : undefined,
      }),
      reply,
    },
    files,
    deps,
  );

  return { success: true };
}

async function getMailboxSettings({ accessToken, fetcher }: OutlookRuntimeDeps) {
  return outlookJsonRequest("me/mailboxSettings", {
    accessToken,
    fetcher,
  });
}

async function updateMailboxSettings(input: Record<string, unknown>, { accessToken, fetcher }: OutlookRuntimeDeps) {
  return outlookJsonRequest("me/mailboxSettings", {
    accessToken,
    fetcher,
    method: "PATCH",
    body: buildMailboxSettingsPayload(input),
  });
}

function buildMessageWritePayload(
  input: Record<string, unknown>,
  options: {
    requireSubject: boolean;
    requireBody: boolean;
  },
) {
  const payload = compactObject({
    subject:
      typeof input.subject === "string"
        ? input.subject
        : options.requireSubject
          ? requiredString(input.subject, "subject")
          : undefined,
    body:
      typeof input.body === "string"
        ? {
            contentType: normalizeMessageBodyContentType(input.isHtml),
            content: input.body,
          }
        : options.requireBody
          ? {
              contentType: normalizeMessageBodyContentType(input.isHtml),
              content: requiredString(input.body, "body"),
            }
          : undefined,
    toRecipients: normalizeRecipients(input.toRecipients),
    ccRecipients: normalizeRecipients(input.ccRecipients),
    bccRecipients: normalizeRecipients(input.bccRecipients),
    replyTo: normalizeRecipients(input.replyTo),
    importance: typeof input.importance === "string" ? input.importance : undefined,
    categories: Array.isArray(input.categories) ? input.categories.map(String) : undefined,
  });

  return payload;
}

function buildReplyMessagePayload(input: Record<string, unknown>) {
  return compactObject({
    body:
      typeof input.body === "string"
        ? {
            contentType: normalizeMessageBodyContentType(input.isHtml),
            content: input.body,
          }
        : undefined,
  });
}

function normalizeMessageBodyContentType(value: unknown) {
  return value === true ? "HTML" : "Text";
}

function normalizeRecipients(value: unknown) {
  if (!Array.isArray(value)) {
    return undefined;
  }
  if (value.length === 0) {
    return [];
  }

  return value.map((item) => {
    if (typeof item === "string") {
      return {
        emailAddress: {
          address: item,
        },
      };
    }

    const object = asObject(item);
    return {
      emailAddress: compactObject({
        address: requiredString(object.address, "address"),
        name: typeof object.name === "string" ? object.name : undefined,
      }),
    };
  });
}

function buildMailboxSettingsPayload(input: Record<string, unknown>) {
  return compactObject({
    automaticRepliesSetting:
      input.automaticRepliesSetting && typeof input.automaticRepliesSetting === "object"
        ? buildAutomaticRepliesSettingPayload(asObject(input.automaticRepliesSetting))
        : undefined,
    dateFormat: typeof input.dateFormat === "string" ? input.dateFormat : undefined,
    delegateMeetingMessageDeliveryOptions:
      typeof input.delegateMeetingMessageDeliveryOptions === "string"
        ? input.delegateMeetingMessageDeliveryOptions
        : undefined,
    language:
      input.language && typeof input.language === "object" ? buildLanguagePayload(asObject(input.language)) : undefined,
    timeFormat: typeof input.timeFormat === "string" ? input.timeFormat : undefined,
    timeZone: typeof input.timeZone === "string" ? input.timeZone : undefined,
    workingHours:
      input.workingHours && typeof input.workingHours === "object"
        ? buildWorkingHoursPayload(asObject(input.workingHours))
        : undefined,
  });
}

function buildAutomaticRepliesSettingPayload(value: Record<string, unknown>) {
  return compactObject({
    status: typeof value.status === "string" ? value.status : undefined,
    externalAudience: typeof value.externalAudience === "string" ? value.externalAudience : undefined,
    scheduledStartDateTime:
      value.scheduledStartDateTime && typeof value.scheduledStartDateTime === "object"
        ? buildDateTimeTimeZonePayload(asObject(value.scheduledStartDateTime))
        : undefined,
    scheduledEndDateTime:
      value.scheduledEndDateTime && typeof value.scheduledEndDateTime === "object"
        ? buildDateTimeTimeZonePayload(asObject(value.scheduledEndDateTime))
        : undefined,
    internalReplyMessage: typeof value.internalReplyMessage === "string" ? value.internalReplyMessage : undefined,
    externalReplyMessage: typeof value.externalReplyMessage === "string" ? value.externalReplyMessage : undefined,
  });
}

function buildLanguagePayload(value: Record<string, unknown>) {
  return compactObject({
    locale: requiredString(value.locale, "locale"),
    displayName: typeof value.displayName === "string" ? value.displayName : undefined,
  });
}

function buildWorkingHoursPayload(value: Record<string, unknown>) {
  return compactObject({
    daysOfWeek: Array.isArray(value.daysOfWeek) ? value.daysOfWeek.map(String) : undefined,
    startTime: typeof value.startTime === "string" ? value.startTime : undefined,
    endTime: typeof value.endTime === "string" ? value.endTime : undefined,
    timeZone:
      typeof value.timeZone === "string"
        ? { name: value.timeZone }
        : value.timeZone && typeof value.timeZone === "object"
          ? compactObject({
              name: requiredString(asObject(value.timeZone).name, "timeZone.name"),
            })
          : undefined,
  });
}

function buildDateTimeTimeZonePayload(value: Record<string, unknown>) {
  return {
    dateTime: requiredString(value.dateTime, "dateTime"),
    timeZone: requiredString(value.timeZone, "timeZone"),
  };
}

function requiredString(value: unknown, field: string) {
  if (typeof value === "string" && value.trim().length > 0) {
    return value;
  }

  throw new ProviderRequestError(400, `${field} is required`);
}

function asObject(value: unknown): Record<string, unknown> {
  return requiredRecord(value, "object input", (message) => new ProviderRequestError(400, message));
}
