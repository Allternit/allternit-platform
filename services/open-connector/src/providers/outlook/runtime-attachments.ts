import type { OAuthProviderContext } from "../provider-runtime.ts";
import type { MailFile } from "../mail-attachments.ts";
import type { ReplyAddress, ResolvedReply } from "../mail-reply.ts";

import { assertDownloadSize, mailFileOutput } from "../mail-attachments.ts";
import { ProviderRequestError } from "../provider-runtime.ts";
import { outlookJsonRequest, outlookRequest } from "./runtime-shared.ts";

// Limits from learn.microsoft.com/graph/outlook-large-attachments: a file under 3 MB is one POST, one
// of 3 to 150 MB needs an upload session, sent in ranges of less than 4 MB.
const uploadSessionBytes = 3 * 1024 * 1024;
const uploadRangeBytes = 3 * 1024 * 1024;
/** Graph takes 4 MB per request; a message whose files fit under this goes out in one call. */
const singleRequestBytes = 3_500_000;
const maxListedAttachments = 250;

interface GraphAttachment {
  "@odata.type"?: string;
  id?: string;
  name?: string | null;
  contentType?: string | null;
  size?: number;
  isInline?: boolean;
}

/** A file as Graph takes it inside a message. */
export function graphFile(file: MailFile): Record<string, unknown> {
  return {
    "@odata.type": "#microsoft.graph.fileAttachment",
    name: file.filename,
    contentType: file.contentType,
    contentBytes: Buffer.from(file.bytes).toString("base64"),
  };
}

export async function listAttachments(messageId: string, deps: OAuthProviderContext) {
  const attachments: Array<ReturnType<typeof describeAttachment>> = [];
  let next: string | undefined = attachmentsPath(messageId);
  let query: Record<string, string> | undefined = { $select: "id,name,contentType,size,isInline" };
  while (next) {
    const page: { value?: GraphAttachment[]; "@odata.nextLink"?: string } = await outlookJsonRequest(next, {
      accessToken: deps.accessToken,
      fetcher: deps.fetcher,
      query,
      // Only links Graph itself returned, never caller input.
      absoluteUrlPolicy: "calendar",
    });
    attachments.push(...(page.value ?? []).map(describeAttachment));
    if (attachments.length > maxListedAttachments) {
      throw new ProviderRequestError(400, "This message has too many attachments to list.");
    }
    next = page["@odata.nextLink"];
    query = undefined;
  }
  return { attachments };
}

export async function getAttachment(messageId: string, attachmentId: string, deps: OAuthProviderContext) {
  const path = `${attachmentsPath(messageId)}/${encodeURIComponent(attachmentId)}`;
  const request = { accessToken: deps.accessToken, fetcher: deps.fetcher };
  const found = describeAttachment(
    await outlookJsonRequest<GraphAttachment>(path, {
      ...request,
      query: { $select: "id,name,contentType,size,isInline" },
    }),
  );
  if (!found.downloadable) {
    throw new ProviderRequestError(
      400,
      "This attachment is a cloud link or an Outlook item, not a file. Open it in Outlook.",
    );
  }
  // Outlook's size includes some overhead: stop only what is clearly too large, then check the bytes.
  assertDownloadSize(Math.floor(found.size / 1.4));
  const content = await outlookRequest(`${path}/$value`, request);
  return mailFileOutput({
    filename: found.filename,
    contentType: found.contentType,
    bytes: new Uint8Array(await content.arrayBuffer()),
  });
}

interface OutgoingMessage {
  /** The call that sends everything at once. */
  path: string;
  body: Record<string, unknown>;
  files: MailFile[];
  /** The call that makes the same message as a draft, without its files. */
  draft?: DraftMessage;
}

interface DraftMessage {
  path: string;
  body: Record<string, unknown>;
  /** For a reply: the exact recipients and subject to put on the draft Outlook makes. */
  reply?: ResolvedReply;
}

/** Send a message in one request when its files fit, and as a draft otherwise. */
export async function sendWithFiles(message: OutgoingMessage, deps: OAuthProviderContext): Promise<void> {
  const request = { accessToken: deps.accessToken, fetcher: deps.fetcher, method: "POST" };
  if (message.files.length === 0 || Buffer.byteLength(JSON.stringify(message.body)) <= singleRequestBytes) {
    await outlookRequest(message.path, { ...request, body: message.body });
    return;
  }
  if (!message.draft) {
    throw new ProviderRequestError(
      413,
      "Outlook can send files this large only when the message is kept in Sent Items. Nothing was sent.",
    );
  }

  await sendDraftMessage(message.draft, message.files, deps);
}

/**
 * Make a draft, add the files, send it. When a step before the send fails nothing has gone out: the
 * draft is removed and the error is a 4xx, so the person's approval can be used again.
 */
export async function sendDraftMessage(
  message: DraftMessage,
  files: MailFile[],
  deps: OAuthProviderContext,
): Promise<void> {
  const request = { accessToken: deps.accessToken, fetcher: deps.fetcher, method: "POST" };
  let draftPath: string | undefined;
  try {
    const draft = await outlookJsonRequest<{ id?: string }>(message.path, { ...request, body: message.body });
    if (!draft.id) throw new ProviderRequestError(502, "Outlook returned no draft");
    draftPath = `me/messages/${encodeURIComponent(draft.id)}`;
    if (message.reply) await addressDraft(draftPath, message.reply, deps);
    for (const file of files) {
      if (file.bytes.length < uploadSessionBytes) {
        await outlookRequest(`${draftPath}/attachments`, { ...request, body: graphFile(file) });
      } else {
        await uploadFile(draftPath, file, deps);
      }
    }
  } catch (error) {
    await removeDraft(draftPath, deps);
    throw notSent(error);
  }

  try {
    await outlookRequest(`${draftPath}/send`, request);
  } catch (error) {
    // A clear refusal: nothing went out. After anything else the message may have been sent, so the
    // draft stays for the person to look at.
    if (error instanceof ProviderRequestError && error.status < 500 && error.status !== 408) {
      await removeDraft(draftPath, deps);
    }
    throw error;
  }
}

/** Put exactly the approved recipients and subject on a reply draft, and check that Outlook kept them. */
async function addressDraft(draftPath: string, reply: ResolvedReply, deps: OAuthProviderContext): Promise<void> {
  const recipients = (entries: ReplyAddress[]) => entries.map((emailAddress) => ({ emailAddress }));
  const saved = await outlookJsonRequest<Record<string, Array<{ emailAddress?: { address?: string } }> | undefined>>(
    draftPath,
    {
      accessToken: deps.accessToken,
      fetcher: deps.fetcher,
      method: "PATCH",
      body: {
        toRecipients: recipients(reply.to),
        ccRecipients: recipients(reply.cc),
        bccRecipients: recipients(reply.bcc),
        subject: reply.subject,
      },
    },
  );
  const key = (list: Array<string | undefined>) => [...new Set(list.map((item) => item?.toLowerCase()))].sort().join();
  for (const field of ["to", "cc", "bcc"] as const) {
    const kept = (saved[`${field}Recipients`] ?? []).map((entry) => entry.emailAddress?.address);
    if (key(kept) !== key(reply[field].map((entry) => entry.address))) {
      throw new ProviderRequestError(409, "Outlook did not keep the approved recipients.");
    }
  }
}

async function uploadFile(draftPath: string, file: MailFile, deps: OAuthProviderContext): Promise<void> {
  const session = await outlookJsonRequest<{ uploadUrl?: string }>(`${draftPath}/attachments/createUploadSession`, {
    accessToken: deps.accessToken,
    fetcher: deps.fetcher,
    body: {
      AttachmentItem: {
        attachmentType: "file",
        name: file.filename,
        contentType: file.contentType,
        size: file.bytes.length,
      },
    },
  });
  const url = microsoftUploadUrl(session.uploadUrl);
  for (let start = 0; start < file.bytes.length; start += uploadRangeBytes) {
    const range = file.bytes.slice(start, start + uploadRangeBytes);
    // The address carries its own permission; Graph's documentation says to send no authorization.
    const response = await deps.fetcher(url, {
      method: "PUT",
      headers: {
        "content-type": "application/octet-stream",
        "content-range": `bytes ${start}-${start + range.length - 1}/${file.bytes.length}`,
      },
      body: range,
    });
    if (!response.ok) {
      throw new ProviderRequestError(response.status, `Outlook refused a file (${response.status}).`);
    }
  }
}

/** Mail content goes only to Microsoft, over TLS. */
function microsoftUploadUrl(value: string | undefined): string {
  const url = value && URL.canParse(value) ? new URL(value) : undefined;
  const known = ["office.com", "office365.com", "outlook.com", "live.com", "graph.microsoft.com"];
  const isKnown = known.some((host) => url?.hostname === host || url?.hostname.endsWith(`.${host}`));
  if (!url || url.protocol !== "https:" || !isKnown) {
    throw new ProviderRequestError(502, "Outlook returned an unexpected upload address");
  }
  return url.toString();
}

async function removeDraft(draftPath: string | undefined, deps: OAuthProviderContext): Promise<void> {
  if (!draftPath) return;
  // Best effort: a draft left behind is not sent mail.
  await outlookRequest(draftPath, { accessToken: deps.accessToken, fetcher: deps.fetcher, method: "DELETE" }).catch(
    () => undefined,
  );
}

function notSent(error: unknown): ProviderRequestError {
  const status = error instanceof ProviderRequestError && error.status < 500 ? error.status : 409;
  const reason = error instanceof ProviderRequestError ? error.message : "Outlook did not answer.";
  return new ProviderRequestError(status, `The message could not be prepared: ${reason} Nothing was sent.`);
}

function describeAttachment(attachment: GraphAttachment) {
  return {
    attachmentId: attachment.id ?? "",
    filename: attachment.name || "attachment",
    contentType: attachment.contentType || "application/octet-stream",
    size: attachment.size ?? 0,
    isInline: attachment.isInline === true,
    downloadable: attachment["@odata.type"] === "#microsoft.graph.fileAttachment",
  };
}

function attachmentsPath(messageId: string): string {
  return `me/messages/${encodeURIComponent(messageId)}/attachments`;
}
