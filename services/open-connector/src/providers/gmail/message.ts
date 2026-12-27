import type { MailFile } from "../mail-attachments.ts";
import type { ReplyAddress, ResolvedReply } from "../mail-reply.ts";

import { replyAddress, replySubject, replyToDiffers } from "../mail-reply.ts";
import { ProviderRequestError } from "../provider-runtime.ts";

export interface GmailMessageHeader {
  name: string;
  value: string;
}

export interface GmailMessagePart {
  /** Immutable, unlike body.attachmentId, which changes from one read to the next. */
  partId?: string;
  mimeType?: string;
  filename?: string;
  headers?: GmailMessageHeader[];
  body?: {
    attachmentId?: string;
    data?: string;
    size?: number;
  };
  parts?: GmailMessagePart[];
}

export interface GmailMessageResource {
  id: string;
  threadId: string;
  historyId?: string;
  internalDate?: string;
  labelIds?: string[];
  snippet?: string;
  raw?: string;
  payload?: GmailMessagePart;
}

export interface GmailDraftResource {
  id: string;
  message: GmailMessageResource;
}

export interface GmailThreadResource {
  id: string;
  historyId?: string;
  snippet?: string;
  messages?: GmailMessageResource[];
}

export interface GmailAttachmentSummary {
  /** The part id: what get_attachment takes. */
  attachmentId: string;
  filename: string;
  mimeType: string;
  size: number;
}

export interface NormalizedGmailMessage {
  messageId: string;
  threadId: string;
  labelIds: string[];
  subject: string;
  sender: string;
  to: string;
  preview: {
    subject: string;
    body: string;
  };
  payload: GmailMessagePart | null;
  messageText: string;
  attachmentList: GmailAttachmentSummary[];
  messageTimestamp: string;
  raw?: string;
}

export interface GmailMessageSummary {
  messageId: string;
  threadId: string;
  labelIds: string[];
  subject: string;
  sender: string;
  to: string;
  messageTimestamp: string;
}

export interface MimeMessageInput {
  to: string[];
  cc?: string[];
  bcc?: string[];
  subject?: string;
  body?: string;
  isHtml?: boolean;
  from?: string;
  inReplyTo?: string;
  references?: string;
  attachments?: MailFile[];
}

export function summarizeGmailMessage(resource: GmailMessageResource): GmailMessageSummary {
  const headers = resource.payload?.headers ?? [];
  return {
    messageId: resource.id,
    threadId: resource.threadId,
    labelIds: resource.labelIds ?? [],
    subject: readHeader(headers, "Subject"),
    sender: readHeader(headers, "From"),
    to: readHeader(headers, "To"),
    messageTimestamp: toMessageTimestamp(resource.internalDate, readHeader(headers, "Date")),
  };
}

export function normalizeGmailMessage(resource: GmailMessageResource): NormalizedGmailMessage {
  const payload = resource.payload ?? null;
  const summary = summarizeGmailMessage(resource);
  const messageText = extractBodyContent(payload).body;

  return {
    ...summary,
    preview: {
      subject: summary.subject,
      body: resource.snippet ?? messageText.slice(0, 200),
    },
    payload,
    messageText,
    attachmentList: collectAttachments(payload),
    ...(resource.raw ? { raw: resource.raw } : {}),
  };
}

export function readHeader(headers: GmailMessageHeader[], name: string): string {
  return headers.find((header) => header.name.toLowerCase() === name.toLowerCase())?.value ?? "";
}

/** What answering `resource` sends: the recipients, the subject and the threading headers. */
export function resolveReply(
  resource: GmailMessageResource,
  recipients: Recipients = { to: [], cc: [], bcc: [] },
): { reply: ResolvedReply; references: string; inReplyTo: string } {
  const headers = resource.payload?.headers ?? [];
  const from = parseAddressList(readHeader(headers, "From")).slice(0, 1).map(parseReplyAddress);
  const replyTo = parseAddressList(readHeader(headers, "Reply-To")).slice(0, 1).map(parseReplyAddress);
  const sender = replyTo.length > 0 ? replyTo : from;
  const to = recipients.to.length > 0 ? recipients.to.map(parseReplyAddress) : sender;
  if (to.length === 0) {
    throw new ProviderRequestError(400, "This message has no address to reply to. Nothing was sent.");
  }
  return {
    reply: {
      to,
      cc: recipients.cc.map(parseReplyAddress),
      bcc: recipients.bcc.map(parseReplyAddress),
      subject: replySubject(readHeader(headers, "Subject")),
      inReplyToFrom: from[0] ?? null,
      replyToDiffers: recipients.to.length === 0 && replyToDiffers(replyTo, from),
      messageId: resource.id,
    },
    references: readHeader(headers, "References") || readHeader(headers, "Message-ID") || resource.id,
    inReplyTo: readHeader(headers, "Message-ID") || resource.id,
  };
}

/** `Ann <ann@example.com>` or a bare address. */
function parseReplyAddress(value: string): ReplyAddress {
  const named = /^(.*)<([^<>]*)>$/s.exec(value.trim());
  if (!named) return replyAddress(value);
  const name = named[1].trim().replace(/^"(.*)"$/s, "$1");
  return replyAddress(named[2], name.replace(/\\(.)/gs, "$1"));
}

/** A checked address as a header holds it. */
export function formatReplyAddress({ address, name }: ReplyAddress): string {
  if (!name) return address;
  const phrase = /^[\x20-\x7e]*$/.test(name) ? `"${name.replace(/["\\]/g, "\\$&")}"` : encodeSubject(name);
  return `${phrase} <${address}>`;
}

export function encodeMimeMessage(input: MimeMessageInput): string {
  return buildMimeMessage(input).toString("base64url");
}

/** The message as RFC 822 bytes. */
export function buildMimeMessage(input: MimeMessageInput): Buffer {
  const files = input.attachments ?? [];
  const boundary = `allternit_${crypto.randomUUID()}`;
  const textHeaders = [
    `Content-Type: ${input.isHtml ? "text/html" : "text/plain"}; charset=UTF-8`,
    "Content-Transfer-Encoding: base64",
  ];
  const headers = [
    headerLine("From", joinAddresses(input.from ? [input.from] : [])),
    headerLine("To", joinAddresses(input.to)),
    headerLine("Cc", joinAddresses(input.cc ?? [])),
    headerLine("Bcc", joinAddresses(input.bcc ?? [])),
    headerLine("Subject", encodeSubject(input.subject ?? "")),
    headerLine("In-Reply-To", input.inReplyTo),
    headerLine("References", input.references),
    "MIME-Version: 1.0",
    ...(files.length > 0 ? [`Content-Type: multipart/mixed; boundary="${boundary}"`] : textHeaders),
  ].filter(Boolean);

  const body = Buffer.from(input.body ?? "", "utf8").toString("base64");
  if (files.length === 0) {
    return Buffer.from(`${headers.join("\r\n")}\r\n\r\n${body}`, "utf8");
  }

  const parts = [
    `--${boundary}\r\n${textHeaders.join("\r\n")}\r\n\r\n${wrapBase64(body)}\r\n`,
    ...files.map((file) =>
      [
        `--${boundary}`,
        `Content-Type: ${file.contentType}`,
        `Content-Disposition: attachment; ${filenameParameters(file.filename)}`,
        "Content-Transfer-Encoding: base64",
        "",
        wrapBase64(Buffer.from(file.bytes).toString("base64")),
        "",
      ].join("\r\n"),
    ),
    `--${boundary}--\r\n`,
  ];
  return Buffer.from(`${headers.join("\r\n")}\r\n\r\n${parts.join("")}`, "utf8");
}

/** MIME lines hold at most 76 base64 characters. */
function wrapBase64(value: string): string {
  return value.replace(/.{76}(?=.)/g, "$&\r\n");
}

/** A name in plain ASCII, plus the exact name (RFC 2231) when it has other characters. */
function filenameParameters(filename: string): string {
  const ascii = filename.replace(/[^\x20-\x7e]/gu, "_").replace(/["\\]/g, "\\$&");
  if (/^[\x20-\x7e]*$/.test(filename)) return `filename="${ascii}"`;
  const encoded = encodeURIComponent(filename).replace(
    /['()*]/g,
    (char) => `%${char.charCodeAt(0).toString(16).toUpperCase()}`,
  );
  return `filename="${ascii}"; filename*=UTF-8''${encoded}`;
}

/** The part an attachment id from `attachmentList` names. */
export function findAttachmentPart(payload: GmailMessagePart | undefined, id: string): GmailMessagePart | undefined {
  if (!payload) return undefined;
  if (payload.filename && attachmentPartId(payload) === id) return payload;
  for (const part of payload.parts ?? []) {
    const found = findAttachmentPart(part, id);
    if (found) return found;
  }
  return undefined;
}

/** Gmail leaves the part id of a message that is itself one file empty. */
function attachmentPartId(part: GmailMessagePart): string {
  return part.partId || "root";
}

export function parseAddressList(value: string): string[] {
  const addresses: string[] = [];
  let current = "";
  let inQuotes = false;
  let angleDepth = 0;
  let escaped = false;

  for (const char of value) {
    if (escaped) {
      current += char;
      escaped = false;
      continue;
    }

    if (char === "\\") {
      current += char;
      if (inQuotes) {
        escaped = true;
      }
      continue;
    }

    if (char === '"') {
      inQuotes = !inQuotes;
      current += char;
      continue;
    }

    if (!inQuotes) {
      if (char === "<") {
        angleDepth += 1;
      } else if (char === ">" && angleDepth > 0) {
        angleDepth -= 1;
      } else if (char === "," && angleDepth === 0) {
        const address = current.trim();
        if (address) {
          addresses.push(address);
        }
        current = "";
        continue;
      }
    }

    current += char;
  }

  const address = current.trim();
  if (address) {
    addresses.push(address);
  }

  return addresses;
}

export function firstAddress(value: string): string {
  return parseAddressList(value)[0] ?? "";
}

export function extractBodyContent(payload: GmailMessagePart | null): {
  body: string;
  isHtml: boolean;
} {
  if (!payload) {
    return { body: "", isHtml: false };
  }

  if (payload.mimeType === "text/plain" && payload.body?.data) {
    return {
      body: decodeBase64Url(payload.body.data),
      isHtml: false,
    };
  }

  if (payload.mimeType === "text/html" && payload.body?.data) {
    return {
      body: decodeBase64Url(payload.body.data),
      isHtml: true,
    };
  }

  for (const part of payload.parts ?? []) {
    const content = extractBodyContent(part);
    if (content.body) {
      return content;
    }
  }

  if (payload.body?.data && (!payload.mimeType || payload.mimeType.startsWith("text/"))) {
    return {
      body: decodeBase64Url(payload.body.data),
      isHtml: payload.mimeType === "text/html",
    };
  }

  return { body: "", isHtml: false };
}

export function normalizeThreadId(value: unknown): string {
  return String(value ?? "")
    .replace(/^thread-f:/i, "")
    .replace(/^msg-f:/i, "")
    .trim();
}

export function normalizeMessageId(value: unknown): string {
  return String(value ?? "").trim();
}

interface RecipientsInput {
  to?: unknown;
  recipientEmail?: unknown;
  extraRecipients?: unknown;
  cc?: unknown;
  bcc?: unknown;
}

export interface Recipients {
  to: string[];
  cc: string[];
  bcc: string[];
}

export function buildRecipients(input: RecipientsInput): Recipients {
  const primaryTo = optionalAddressList(input.to);
  const recipientEmail = optionalAddressList(input.recipientEmail);
  const extraRecipients = optionalAddressList(input.extraRecipients);

  return {
    to: [...primaryTo, ...recipientEmail, ...extraRecipients],
    cc: optionalAddressList(input.cc),
    bcc: optionalAddressList(input.bcc),
  };
}

function collectAttachments(payload: GmailMessagePart | null): GmailAttachmentSummary[] {
  if (!payload) {
    return [];
  }

  const attachments: GmailAttachmentSummary[] = [];
  if (payload.filename) {
    attachments.push({
      attachmentId: attachmentPartId(payload),
      filename: payload.filename,
      mimeType: payload.mimeType ?? "application/octet-stream",
      size: payload.body?.size ?? 0,
    });
  }

  for (const part of payload.parts ?? []) {
    attachments.push(...collectAttachments(part));
  }

  return attachments;
}

function decodeBase64Url(value: string) {
  return Buffer.from(value, "base64url").toString("utf8");
}

function toMessageTimestamp(internalDate?: string, fallbackDate?: string) {
  if (internalDate) {
    const parsed = Number(internalDate);
    if (Number.isFinite(parsed)) {
      const date = new Date(parsed);
      if (!Number.isNaN(date.getTime())) {
        return date.toISOString();
      }
    }
  }

  if (fallbackDate) {
    const parsed = new Date(fallbackDate);
    if (!Number.isNaN(parsed.getTime())) {
      return parsed.toISOString();
    }
  }

  return "";
}

function encodeSubject(subject: string) {
  return subject.split("").every((char) => char.charCodeAt(0) <= 0x7f)
    ? subject
    : `=?UTF-8?B?${Buffer.from(subject, "utf8").toString("base64")}?=`;
}

function joinAddresses(addresses: string[]) {
  return addresses.filter(Boolean).join(", ");
}

function headerLine(name: string, value?: string) {
  // One header, one line: a line break in a value would add headers, such as a hidden Bcc.
  const line = value?.replace(/[\r\n\0]+/g, " ").trim();
  return line ? `${name}: ${line}` : "";
}

function optionalAddressList(value: unknown): string[] {
  if (Array.isArray(value)) {
    return value.map((item) => String(item).trim()).filter(Boolean);
  }

  const stringValue = String(value ?? "").trim();
  return stringValue ? [stringValue] : [];
}
