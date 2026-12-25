import type { CredentialValidationResult, CredentialValidators, ProviderExecutors } from "../../core/types.ts";
import type { ReplyAddress, ResolvedReply } from "../mail-reply.ts";
import type { ImapFlow, FetchMessageObject, SearchObject } from "imapflow";
import type { Transporter } from "nodemailer";

import { optionalRecord, optionalString, requiredString } from "../../core/cast.ts";
import { mailFileOutput, readMailAttachments } from "../mail-attachments.ts";
import { assertApprovedReply, replyAddress, replySubject, replyToDiffers } from "../mail-reply.ts";
import { defineProviderExecutors, ProviderRequestError, requireCustomCredential } from "../provider-runtime.ts";
import type { ExecutionContext } from "../../core/types.ts";
import type { ProviderFetch } from "../provider-runtime.ts";

interface GenericEmailCredentials {
  email: string;
  password: string;
  imapHost: string;
  imapPort: string;
  smtpHost: string;
  smtpPort: string;
  allowSelfSignedLocal: boolean;
}

interface GenericEmailContext {
  values: Record<string, string>;
  fetcher: ProviderFetch;
}

function parseCredentials(values: Record<string, string>): GenericEmailCredentials {
  return {
    email: requiredString(values.email, "email", (m) => new ProviderRequestError(400, m)),
    password: requiredString(values.password, "password", (m) => new ProviderRequestError(400, m)),
    imapHost: requiredString(values.imapHost, "imapHost", (m) => new ProviderRequestError(400, m)),
    imapPort: values.imapPort?.trim() || "993",
    smtpHost: requiredString(values.smtpHost, "smtpHost", (m) => new ProviderRequestError(400, m)),
    smtpPort: values.smtpPort?.trim() || "587",
    allowSelfSignedLocal: values.allowSelfSignedLocal?.trim() === "true",
  };
}

const LOCAL_HOSTS = new Set(["127.0.0.1", "localhost"]);

/**
 * Proton Mail Bridge serves a self-signed certificate on the loopback
 * address. Verification is relaxed only when the Proton preset set the flag
 * AND the host is loopback; every other host is always verified.
 */
export function tlsOptionsFor(host: string, allowSelfSignedLocal: boolean): { rejectUnauthorized: false } | undefined {
  return allowSelfSignedLocal && LOCAL_HOSTS.has(host.trim().toLowerCase()) ? { rejectUnauthorized: false } : undefined;
}

const ICLOUD_IMAP_HOST = "imap.mail.me.com";

function isAuthFailure(err: unknown): boolean {
  const e = err as { authenticationFailed?: boolean; message?: string } | null;
  return e?.authenticationFailed === true || /auth|credentials|login/i.test(e?.message ?? "");
}

async function loadImapFlow(): Promise<typeof ImapFlow> {
  const mod = await import("imapflow");
  return (mod.ImapFlow ?? mod.default ?? mod) as typeof ImapFlow;
}

async function loadNodemailer(): Promise<typeof import("nodemailer")> {
  return await import("nodemailer");
}

async function loadMailparser(): Promise<typeof import("mailparser")> {
  return await import("mailparser");
}

async function createImapClient(creds: GenericEmailCredentials): Promise<ImapFlow> {
  const ImapFlow = await loadImapFlow();
  const tls = tlsOptionsFor(creds.imapHost, creds.allowSelfSignedLocal);
  const connectAs = async (user: string): Promise<ImapFlow> => {
    const client = new ImapFlow({
      host: creds.imapHost,
      port: Number(creds.imapPort),
      secure: Number(creds.imapPort) === 993,
      auth: { user, pass: creds.password },
      logger: false,
      ...(tls ? { tls } : {}),
    });
    await client.connect();
    return client;
  };
  try {
    return await connectAs(creds.email);
  } catch (err) {
    // Apple documents that some iCloud accounts log in with the part before @.
    const at = creds.email.indexOf("@");
    if (creds.imapHost.trim().toLowerCase() === ICLOUD_IMAP_HOST && at > 0 && isAuthFailure(err)) {
      return await connectAs(creds.email.slice(0, at));
    }
    throw err;
  }
}

async function createSmtpTransporter(creds: GenericEmailCredentials): Promise<Transporter> {
  const nodemailer = await loadNodemailer();
  return nodemailer.createTransport({
    host: creds.smtpHost,
    port: Number(creds.smtpPort),
    secure: Number(creds.smtpPort) === 465,
    auth: { user: creds.email, pass: creds.password },
    ...(tlsOptionsFor(creds.smtpHost, creds.allowSelfSignedLocal) ? { tls: tlsOptionsFor(creds.smtpHost, creds.allowSelfSignedLocal) } : {}),
  });
}

function normalizeAddress(input: unknown): string | undefined {
  if (typeof input !== "string") return undefined;
  const trimmed = input.trim();
  return trimmed || undefined;
}

function normalizeAddressList(input: unknown): string[] {
  if (typeof input === "string") {
    return input
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
  }
  if (Array.isArray(input)) {
    return input.map(String).map((s) => s.trim()).filter(Boolean);
  }
  return [];
}

export async function validateGenericEmailCredential(
  input: { values: Record<string, string> },
): Promise<CredentialValidationResult> {
  const creds = parseCredentials(input.values);
  let client: ImapFlow | undefined;
  try {
    client = await createImapClient(creds);
    const mailbox = await client.mailboxOpen("INBOX", { readOnly: true });
    return {
      profile: {
        accountId: creds.email,
        displayName: creds.email,
        grantedScopes: [],
      },
      grantedScopes: [],
      metadata: {
        imapHost: creds.imapHost,
        imapPort: creds.imapPort,
        smtpHost: creds.smtpHost,
        smtpPort: creds.smtpPort,
        inboxExists: mailbox.exists > 0,
      },
    };
  } catch (err) {
    throw new ProviderRequestError(
      400,
      err instanceof Error ? `IMAP validation failed: ${err.message}` : "IMAP validation failed",
    );
  } finally {
    await client?.close();
  }
}

async function listFolders(_input: Record<string, unknown>, context: GenericEmailContext): Promise<unknown> {
  const creds = parseCredentials(context.values);
  let client: ImapFlow | undefined;
  try {
    client = await createImapClient(creds);
    const tree = await client.list();
    return {
      folders: tree.map((entry) => ({
        name: entry.path,
        delimiter: entry.delimiter ?? "",
        flags: [...(entry.flags ?? [])],
        // "\\Archive", "\\Trash" and so on: how a caller finds the folder to move to.
        ...(entry.specialUse ? { specialUse: entry.specialUse } : {}),
      })),
    };
  } catch (err) {
    throw providerError(err, "list folders");
  } finally {
    await client?.close();
  }
}

/** What a listing needs per message. Never the source. */
const SUMMARY_FIELDS = { uid: true, envelope: true, flags: true, internalDate: true };

/**
 * One page of the messages matching `criteria`, newest arrival (highest UID)
 * first. The page token is the lowest UID already returned: UIDs only grow and
 * are never reused, so new or removed mail cannot shift the next page.
 */
async function messagePage(
  client: ImapFlow,
  folder: string,
  criteria: SearchObject,
  limit: number,
  pageToken: string | undefined,
): Promise<{ messages: Record<string, unknown>[]; nextPageToken?: string }> {
  const before = pageToken ? Number(pageToken) : undefined;
  if (before !== undefined && !(Number.isInteger(before) && before > 1)) {
    return { messages: [] };
  }

  // SEARCH returns only UIDs; the messages themselves are fetched for this page alone.
  const found = await client.search(
    before === undefined ? criteria : { ...criteria, uid: `1:${before - 1}` },
    { uid: true },
  );
  if (!found) {
    throw new ProviderRequestError(502, "The mail server could not search this folder.");
  }
  const newestFirst = [...found].sort((a, b) => b - a);
  const page = newestFirst.slice(0, limit);
  if (page.length === 0) {
    return { messages: [] };
  }

  const fetched: Array<{ uid: number; summary: Record<string, unknown> }> = [];
  for await (const msg of client.fetch(page.join(","), SUMMARY_FIELDS, { uid: true })) {
    fetched.push({ uid: msg.uid, summary: formatMessageSummary(msg as unknown as Record<string, unknown>, folder) });
  }
  fetched.sort((a, b) => b.uid - a.uid);

  return {
    messages: fetched.map((entry) => entry.summary),
    ...(newestFirst.length > page.length ? { nextPageToken: String(page[page.length - 1]) } : {}),
  };
}

async function listMessages(input: Record<string, unknown>, context: GenericEmailContext): Promise<unknown> {
  const creds = parseCredentials(context.values);
  const folder = optionalString(input.folder) || "INBOX";
  const limit = Math.min(Math.max(Number(input.limit) || 20, 1), 100);

  let client: ImapFlow | undefined;
  try {
    client = await createImapClient(creds);
    await client.mailboxOpen(folder, { readOnly: true });
    const criteria = input.unseenOnly === true ? { seen: false } : { all: true };
    return await messagePage(client, folder, criteria, limit, optionalString(input.pageToken));
  } catch (err) {
    throw providerError(err, "list messages");
  } finally {
    await client?.close();
  }
}

async function getMessage(input: Record<string, unknown>, context: GenericEmailContext): Promise<unknown> {
  const creds = parseCredentials(context.values);
  const folder = optionalString(input.folder) || "INBOX";
  const id = requiredString(input.id, "id", (m) => new ProviderRequestError(400, m));

  let client: ImapFlow | undefined;
  try {
    client = await createImapClient(creds);
    await client.mailboxOpen(folder, { readOnly: true });
    const mailparser = await loadMailparser();

    const uid = await resolveUid(client, id);
    const msg = await client.fetchOne(String(uid), { ...SUMMARY_FIELDS, source: true }, { uid: true });
    if (!msg || !msg.source) {
      throw new ProviderRequestError(404, `Message not found: ${id}`);
    }
    const parsed = await mailparser.simpleParser(msg.source);
    return { message: formatFullMessage(msg as unknown as Record<string, unknown>, parsed, folder) };
  } catch (err) {
    throw providerError(err, "get message");
  } finally {
    await client?.close();
  }
}

async function getAttachment(input: Record<string, unknown>, context: GenericEmailContext): Promise<unknown> {
  const creds = parseCredentials(context.values);
  const folder = optionalString(input.folder) || "INBOX";
  const id = requiredString(input.id, "id", (m) => new ProviderRequestError(400, m));
  const attachmentId = requiredString(input.attachmentId, "attachmentId", (m) => new ProviderRequestError(400, m));

  let client: ImapFlow | undefined;
  try {
    client = await createImapClient(creds);
    await client.mailboxOpen(folder, { readOnly: true });
    const mailparser = await loadMailparser();

    const uid = await resolveUid(client, id);
    const msg = await client.fetchOne(String(uid), { source: true }, { uid: true });
    if (!msg || !msg.source) {
      throw new ProviderRequestError(404, `Message not found: ${id}`);
    }
    const parsed = await mailparser.simpleParser(msg.source);
    const file = (parsed.attachments ?? []).find((_, index) => attachmentIdAt(index) === attachmentId);
    if (!file) {
      throw new ProviderRequestError(404, "This message has no such attachment.");
    }
    return mailFileOutput({ filename: file.filename || undefined, contentType: file.contentType, bytes: file.content });
  } catch (err) {
    throw providerError(err, "get attachment");
  } finally {
    await client?.close();
  }
}

/** A stored message never changes, so a file's place in it names the file. */
function attachmentIdAt(index: number): string {
  return String(index + 1);
}

/** Files for nodemailer: content only, never a path or URL it would read itself. */
function outgoingFiles(value: unknown) {
  return readMailAttachments(value).map((file) => ({
    filename: file.filename,
    contentType: file.contentType,
    content: Buffer.from(file.bytes),
  }));
}

async function searchMessages(input: Record<string, unknown>, context: GenericEmailContext): Promise<unknown> {
  const creds = parseCredentials(context.values);
  const folder = optionalString(input.folder) || "INBOX";
  const q = requiredString(input.q, "q", (m) => new ProviderRequestError(400, m));
  const limit = Math.min(Math.max(Number(input.limit) || 20, 1), 100);

  let client: ImapFlow | undefined;
  try {
    client = await createImapClient(creds);
    await client.mailboxOpen(folder, { readOnly: true });
    const criteria = { or: [{ subject: q }, { from: q }, { to: q }, { body: q }] };
    return await messagePage(client, folder, criteria, limit, optionalString(input.pageToken));
  } catch (err) {
    throw providerError(err, "search messages");
  } finally {
    await client?.close();
  }
}

async function sendMessage(input: Record<string, unknown>, context: GenericEmailContext): Promise<unknown> {
  const creds = parseCredentials(context.values);
  const to = normalizeAddressList(input.to);
  if (to.length === 0) {
    throw new ProviderRequestError(400, "At least one recipient ('to') is required.");
  }
  const attachments = outgoingFiles(input.attachments);

  const transporter = await createSmtpTransporter(creds);
  try {
    const info = await transporter.sendMail({
      from: creds.email,
      to,
      cc: normalizeAddressList(input.cc),
      bcc: normalizeAddressList(input.bcc),
      subject: optionalString(input.subject) || "",
      text: optionalString(input.text),
      html: optionalString(input.html),
      replyTo: normalizeAddress(input.replyTo),
      inReplyTo: optionalString(input.inReplyTo),
      references: normalizeAddressList(input.references),
      attachments,
    });
    return { sent: true, messageId: info.messageId };
  } catch (err) {
    throw providerError(err, "send message");
  } finally {
    transporter.close();
  }
}

/** The message a reply answers and who gets it. `resolve_reply` and the send both use this. */
async function prepareReply(input: Record<string, unknown>, creds: GenericEmailCredentials) {
  const folder = optionalString(input.folder) || "INBOX";
  const id = requiredString(input.id, "id", (m) => new ProviderRequestError(400, m));
  const replyAll = input.replyAll === true;

  let client: ImapFlow | undefined;
  try {
    client = await createImapClient(creds);
    await client.mailboxOpen(folder, { readOnly: true });
    const mailparser = await loadMailparser();

    const uid = await resolveUid(client, id);
    const msg = await client.fetchOne(String(uid), { source: true }, { uid: true });
    if (!msg || !msg.source) {
      throw new ProviderRequestError(404, `Message not found: ${id}`);
    }
    const original = await mailparser.simpleParser(msg.source);

    const checked = (header: unknown) =>
      parsedAddresses(header).map((entry) => replyAddress(entry.address, entry.name));
    const from = checked(original.from);
    const replyTo = checked(original.replyTo);
    // Each address once; reply-all never adds the mailbox itself.
    const seen = new Set<string>();
    const unseen = (entry: ReplyAddress) => {
      const key = entry.address.toLowerCase();
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    };
    const notSelf = (entry: ReplyAddress) => entry.address.toLowerCase() !== creds.email.toLowerCase();
    const sender = replyTo.length > 0 ? replyTo : from;
    const to = [...sender, ...(replyAll ? checked(original.to).filter(notSelf) : [])].filter(unseen);
    const cc = replyAll ? checked(original.cc).filter(notSelf).filter(unseen) : [];
    if (to.length === 0 && cc.length === 0) {
      throw new ProviderRequestError(400, "This message has no address to reply to. Nothing was sent.");
    }

    const inReplyTo = original.messageId ?? undefined;
    const earlier = [original.references ?? original.inReplyTo ?? []].flat().join(" ").split(/\s+/);
    const reply: ResolvedReply = {
      to,
      cc,
      bcc: [],
      subject: replySubject(original.subject ?? ""),
      inReplyToFrom: from[0] ?? null,
      replyToDiffers: replyToDiffers(replyTo, from),
      messageId: inReplyTo ?? String(uid),
    };
    return { reply, inReplyTo, references: [...new Set([...earlier, inReplyTo ?? ""].filter(Boolean))] };
  } finally {
    await client?.close();
  }
}

async function resolveReply(input: Record<string, unknown>, context: GenericEmailContext): Promise<unknown> {
  try {
    return (await prepareReply(input, parseCredentials(context.values))).reply;
  } catch (err) {
    throw providerError(err, "read the message");
  }
}

async function replyToMessage(input: Record<string, unknown>, context: GenericEmailContext): Promise<unknown> {
  const creds = parseCredentials(context.values);
  const text = optionalString(input.text);
  const html = optionalString(input.html);
  if (!text && !html) {
    throw new ProviderRequestError(400, "A reply body ('text' or 'html') is required.");
  }
  const attachments = outgoingFiles(input.attachments);

  try {
    const { reply, inReplyTo, references } = await prepareReply(input, creds);
    assertApprovedReply(input.approvedReply, reply);
    const mailbox = ({ address, name }: ReplyAddress): MailAddress => ({ name: name ?? "", address });
    const transporter = await createSmtpTransporter(creds);
    try {
      const info = await transporter.sendMail({
        from: creds.email,
        to: reply.to.map(mailbox),
        cc: reply.cc.map(mailbox),
        subject: reply.subject,
        text,
        html,
        inReplyTo,
        references,
        attachments,
      });
      return { sent: true, messageId: info.messageId };
    } finally {
      transporter.close();
    }
  } catch (err) {
    throw providerError(err, "reply to message");
  }
}

/** The UID for an id that is either a UID or a Message-ID header. */
async function resolveUid(client: ImapFlow, id: string): Promise<number> {
  const query = /^\d+$/.test(id) ? { uid: id } : { header: { "message-id": id } };
  const found = await client.search(query, { uid: true });
  if (!found || found.length === 0) {
    throw new ProviderRequestError(404, `Message not found: ${id}`);
  }
  return Math.max(...found);
}

async function moveMessage(input: Record<string, unknown>, context: GenericEmailContext): Promise<unknown> {
  const creds = parseCredentials(context.values);
  const folder = optionalString(input.folder) || "INBOX";
  const id = requiredString(input.id, "id", (m) => new ProviderRequestError(400, m));
  const destination = requiredString(input.destination, "destination", (m) => new ProviderRequestError(400, m));
  if (destination === folder) {
    throw new ProviderRequestError(400, "destination must differ from the message's folder");
  }

  let client: ImapFlow | undefined;
  try {
    client = await createImapClient(creds);
    await client.mailboxOpen(folder);
    const uid = await resolveUid(client, id);
    const original = await client.fetchOne(String(uid), { envelope: true }, { uid: true });
    const header = original ? original.envelope?.messageId : undefined;
    const hasMove = client.capabilities.has("MOVE");
    const hasUidPlus = client.capabilities.has("UIDPLUS");
    // Refuse before moving: without UIDPLUS only the Message-ID can find the copy
    // again, and without MOVE either, expunging would delete other messages too.
    if (!hasUidPlus && (!hasMove || !header)) {
      throw new ProviderRequestError(409, "This mail server cannot move this message safely.");
    }

    let moved;
    if (hasMove) {
      moved = await client.messageMove(String(uid), destination, { uid: true });
    } else {
      // Not messageMove: its fallback deletes the source even when the copy fails.
      moved = await client.messageCopy(String(uid), destination, { uid: true });
      if (moved && !(await client.messageDelete(String(uid), { uid: true }))) {
        throw new ProviderRequestError(502, `Copied to ${destination}, but the original could not be removed.`);
      }
    }
    if (!moved) {
      throw new ProviderRequestError(502, `The mail server refused to move the message to ${destination}.`);
    }

    let newUid = moved.uidMap?.get(uid);
    if (newUid === undefined && header) {
      await client.mailboxOpen(destination, { readOnly: true });
      newUid = await resolveUid(client, header);
    }
    if (newUid === undefined) {
      throw new ProviderRequestError(502, `Moved to ${destination}, but the server did not report the new id.`);
    }
    return { id: String(newUid), folder: destination };
  } catch (err) {
    throw providerError(err, "move message");
  } finally {
    await client?.close();
  }
}

async function setMessageState(input: Record<string, unknown>, context: GenericEmailContext): Promise<unknown> {
  const creds = parseCredentials(context.values);
  const folder = optionalString(input.folder) || "INBOX";
  const id = requiredString(input.id, "id", (m) => new ProviderRequestError(400, m));
  const read = typeof input.read === "boolean" ? input.read : undefined;
  const flagged = typeof input.flagged === "boolean" ? input.flagged : undefined;
  if (read === undefined && flagged === undefined) {
    throw new ProviderRequestError(400, "read or flagged is required");
  }

  let client: ImapFlow | undefined;
  try {
    client = await createImapClient(creds);
    await client.mailboxOpen(folder);
    const uid = await resolveUid(client, id);
    for (const [flag, on] of [["\\Seen", read], ["\\Flagged", flagged]] as const) {
      if (on === undefined) continue;
      const ok = on
        ? await client.messageFlagsAdd(String(uid), [flag], { uid: true })
        : await client.messageFlagsRemove(String(uid), [flag], { uid: true });
      if (!ok) {
        throw new ProviderRequestError(502, "The mail server refused to change the message.");
      }
    }
    return {
      id: String(uid),
      folder,
      ...(read === undefined ? {} : { read }),
      ...(flagged === undefined ? {} : { flagged }),
    };
  } catch (err) {
    throw providerError(err, "set message state");
  } finally {
    await client?.close();
  }
}

interface MailAddress {
  name: string;
  address: string;
}

/** Addresses of a parsed (mailparser) header, including group members. */
function parsedAddresses(header: unknown): MailAddress[] {
  type Entry = { name?: string; address?: string; group?: Entry[] };
  const flatten = (entries: Entry[]): MailAddress[] =>
    entries.flatMap((entry) =>
      entry.group
        ? flatten(entry.group)
        : entry.address
          ? [{ name: entry.name ?? "", address: entry.address }]
          : [],
    );
  return [header ?? []].flat().flatMap((object) => flatten((object as { value?: Entry[] }).value ?? []));
}

/** IMAP envelope addresses are { name, address } objects, not strings. */
function envelopeAddresses(input: unknown): string[] {
  if (!Array.isArray(input)) return normalizeAddressList(input);
  return input
    .map((entry) => {
      if (typeof entry === "string") return entry.trim();
      const { name, address } = (entry ?? {}) as { name?: string; address?: string };
      if (!address) return name ?? "";
      return name ? `${name} <${address}>` : address;
    })
    .filter(Boolean);
}

function formatMessageSummary(msg: Record<string, unknown>, folder: string): Record<string, unknown> {
  const envelope = optionalRecord(msg.envelope) ?? {};
  // imapflow reports flags as a Set and dates as Date objects.
  const flags = msg.flags instanceof Set || Array.isArray(msg.flags) ? [...(msg.flags as Iterable<string>)] : [];
  const date = envelope.date ?? msg.internalDate;
  return {
    id: String(msg.uid ?? msg.seq ?? ""),
    messageId: optionalString(envelope.messageId),
    subject: optionalString(envelope.subject) || "",
    from: envelopeAddresses(envelope.from)[0] || "",
    to: envelopeAddresses(envelope.to),
    cc: envelopeAddresses(envelope.cc),
    bcc: envelopeAddresses(envelope.bcc),
    date: date instanceof Date ? date.toISOString() : optionalString(date),
    folder,
    unread: !flags.includes("\\Seen"),
    flags,
  };
}

function formatFullMessage(
  msg: Record<string, unknown>,
  parsed: Awaited<ReturnType<typeof import("mailparser").simpleParser>>,
  folder: string,
): Record<string, unknown> {
  const summary = formatMessageSummary(msg, folder);
  return {
    ...summary,
    text: parsed.text ?? "",
    html: parsed.html || "",
    attachments: (parsed.attachments ?? []).map((att, index) => ({
      attachmentId: attachmentIdAt(index),
      filename: att.filename ?? "",
      contentType: att.contentType,
      size: att.size,
    })),
  };
}

function providerError(err: unknown, action: string): ProviderRequestError {
  if (err instanceof ProviderRequestError) return err;
  // SMTP 552: over the size the server announces (RFC 1870). It keeps nothing, so nothing was sent.
  if ((err as { responseCode?: number } | null)?.responseCode === 552) {
    return new ProviderRequestError(413, "Your mail server refused this message as too large. Nothing was sent.");
  }
  const message = err instanceof Error ? err.message : String(err);
  return new ProviderRequestError(502, `Failed to ${action}: ${message}`);
}

const actionHandlers: Record<string, (input: Record<string, unknown>, context: GenericEmailContext) => Promise<unknown>> = {
  list_folders: listFolders,
  list_messages: listMessages,
  get_message: getMessage,
  get_attachment: getAttachment,
  search_messages: searchMessages,
  move_message: moveMessage,
  set_message_state: setMessageState,
  send_message: sendMessage,
  resolve_reply: resolveReply,
  reply_to_message: replyToMessage,
};

export const executors: ProviderExecutors = defineProviderExecutors<GenericEmailContext>({
  service: "generic_email",
  handlers: actionHandlers,
  async createContext(context: ExecutionContext, fetcher: ProviderFetch): Promise<GenericEmailContext> {
    const credential = await requireCustomCredential(context, "generic_email");
    return { values: credential.values, fetcher };
  },
});

export const credentialValidators: CredentialValidators = {
  customCredential: validateGenericEmailCredential,
};
