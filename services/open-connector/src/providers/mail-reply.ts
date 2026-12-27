import type { JsonSchema } from "../core/types.ts";

import { s } from "../core/json-schema.ts";
import { ProviderRequestError } from "./provider-runtime.ts";

export interface ReplyAddress {
  address: string;
  name?: string;
}

/**
 * Who a reply goes to, and its subject. The reply's own arguments only name the message it answers,
 * so this is what the person reviews. Each provider has one function that works it out;
 * `resolve_reply` and the send both use that one, and the send uses nothing else.
 */
export interface ResolvedReply {
  to: ReplyAddress[];
  cc: ReplyAddress[];
  bcc: ReplyAddress[];
  subject: string;
  /** The From of the answered message. */
  inReplyToFrom: ReplyAddress | null;
  /** Whether a Reply-To address that is not the From address gets this reply. */
  replyToDiffers: boolean;
  /** The message being answered. */
  messageId: string;
}

const address = s.object(
  { address: s.string({ description: "Email address." }), name: s.string({ description: "Display name." }) },
  { required: ["address"], description: "An address." },
);
const addresses = (description: string): JsonSchema => s.array(address, { description });
const replyFields = (description: string): JsonSchema =>
  s.object(
    {
      to: addresses("To."),
      cc: addresses("Cc."),
      bcc: addresses("Bcc."),
      subject: s.string({ description: "Subject." }),
      inReplyToFrom: s.nullable(address),
      replyToDiffers: s.boolean({ description: "Whether a Reply-To address other than the sender gets the reply." }),
      messageId: s.string({ description: "The message being answered." }),
    },
    {
      required: ["to", "cc", "bcc", "subject", "inReplyToFrom", "replyToDiffers", "messageId"],
      description,
    },
  );

/** Output of `resolve_reply`, the same for every mail provider. */
export const resolvedReplyOutput: JsonSchema = replyFields("Who the reply would go to, and its subject.");

/** The `approvedReply` argument of every reply action. */
export const approvedReplyInput: JsonSchema = replyFields(
  "Set by Allternit, not by the caller: the reply a person approved. Nothing is sent when it no longer matches.",
);

/** One checked address. Anything that could be read in two ways is refused, not guessed. */
export function replyAddress(value: string, name?: string | null): ReplyAddress {
  const email = value.trim();
  if (!/^[^\s\p{C}<>()[\],;:"\\@]+@[^\s\p{C}<>()[\],;:"\\@]+$/u.test(email)) {
    throw new ProviderRequestError(400, "An address on this reply can't be read. Nothing was sent.");
  }
  // Control and text-direction characters can make a name look like another one.
  const shown = replyLine(name ?? "").replace(/\p{C}/gu, "");
  return shown && shown.toLowerCase() !== email.toLowerCase() ? { address: email, name: shown } : { address: email };
}

/** A header value as one line. */
export function replyLine(value: string): string {
  return value.replace(/[\r\n\t\0]+/g, " ").trim();
}

export function replySubject(subject: string): string {
  const line = replyLine(subject);
  return /^re:/i.test(line) ? line : `Re: ${line}`.trim();
}

/** Whether `replyTo` holds an address that is not in `from`. */
export function replyToDiffers(replyTo: ReplyAddress[], from: ReplyAddress[]): boolean {
  const senders = new Set(from.map((entry) => entry.address.toLowerCase()));
  return replyTo.some((entry) => !senders.has(entry.address.toLowerCase()));
}

/**
 * Stop a reply that is not the one the person approved. A 4xx: nothing went out, so the runtime
 * gives the approval back and the next call opens a new review.
 */
export function assertApprovedReply(approved: unknown, reply: ResolvedReply): void {
  if (approved === undefined) return;
  if (replyKey(approved as ResolvedReply) !== replyKey(reply)) {
    throw new ProviderRequestError(
      409,
      "The recipients of this reply changed after it was approved. Nothing was sent. Review it again.",
    );
  }
}

/** The same text for the same reply, whatever order its keys arrive in. */
function replyKey(reply: ResolvedReply): string {
  const list = (entries: ReplyAddress[]) => entries.map((entry) => [entry.address, entry.name ?? ""]);
  return JSON.stringify([
    list(reply.to),
    list(reply.cc),
    list(reply.bcc),
    reply.subject,
    list(reply.inReplyToFrom ? [reply.inReplyToFrom] : []),
    reply.replyToDiffers,
    reply.messageId,
  ]);
}
