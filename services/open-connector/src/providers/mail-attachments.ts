import type { JsonSchema } from "../core/types.ts";

import { base64Bytes, optionalString } from "../core/cast.ts";
import { s } from "../core/json-schema.ts";
import { ProviderRequestError } from "./provider-runtime.ts";

/**
 * Files on one message, together, before base64. Gmail and Outlook.com document 25 MB for personal
 * accounts (support.google.com/mail/answer/6584, "Sending limits in Outlook.com"). An account or
 * server with a lower limit refuses the message itself. The Allternit runtime uses the same number.
 */
export const maxMailAttachmentBytes = 25 * 1024 * 1024;
const maxMailAttachments = 20;
const maxFilenameBytes = 255;

export interface MailFile {
  filename: string;
  contentType: string;
  bytes: Uint8Array<ArrayBuffer>;
}

/** The `attachments` argument, the same for every mail provider. */
export const mailAttachmentsInput: JsonSchema = s.array(
  s.object(
    {
      filename: s.string({ minLength: 1, description: "File name, without a path." }),
      contentType: s.string({ description: "MIME type. Default application/octet-stream." }),
      contentBase64: s.string({ minLength: 1, description: "File content as standard base64." }),
    },
    { required: ["filename", "contentBase64"], description: "A file to attach." },
  ),
  { maxItems: maxMailAttachments, description: "Files to attach, 25 MB together." },
);

/** What `get_attachment` returns, the same for every mail provider. */
export const mailAttachmentOutput: JsonSchema = s.object(
  {
    filename: s.string({ description: "File name." }),
    contentType: s.string({ description: "MIME type." }),
    size: s.integer({ description: "Size in bytes." }),
    contentBase64: s.string({ description: "File content as standard base64." }),
  },
  { required: ["filename", "contentType", "size", "contentBase64"], description: "An attached file." },
);

/** Check and decode the `attachments` argument. Throws before anything is sent. */
export function readMailAttachments(value: unknown): MailFile[] {
  if (value === undefined || value === null) return [];
  if (!Array.isArray(value)) throw badRequest("attachments must be a list");
  if (value.length > maxMailAttachments) {
    throw badRequest(`A message can have at most ${maxMailAttachments} attachments. Nothing was sent.`);
  }

  let total = 0;
  return value.map((entry, index) => {
    const file = (entry ?? {}) as Record<string, unknown>;
    const encoded = typeof file.contentBase64 === "string" ? file.contentBase64 : "";
    // Before decoding, so an oversized list is not decoded in full.
    if (total + Math.floor(encoded.length / 4) * 3 > maxMailAttachmentBytes + 2) throw tooLarge();
    const bytes = base64Bytes(encoded, `attachments[${index}].contentBase64`, badRequest);
    total += bytes.length;
    if (total > maxMailAttachmentBytes) throw tooLarge();
    return { filename: readFilename(file.filename), contentType: readContentType(file.contentType), bytes };
  });
}

export function mailFileOutput(file: { filename?: string; contentType?: string; bytes: Uint8Array }): {
  filename: string;
  contentType: string;
  size: number;
  contentBase64: string;
} {
  assertDownloadSize(file.bytes.length);
  return {
    filename: file.filename || "attachment",
    contentType: file.contentType || "application/octet-stream",
    size: file.bytes.length,
    contentBase64: Buffer.from(file.bytes).toString("base64"),
  };
}

export function assertDownloadSize(size: number): void {
  if (size > maxMailAttachmentBytes) {
    throw new ProviderRequestError(
      413,
      `This attachment is over ${megabytes(maxMailAttachmentBytes)} MB. Open it in your mail app.`,
    );
  }
}

function readFilename(value: unknown): string {
  const name = optionalString(value) ?? "";
  // Control and text-direction characters can make a name read as another one ("exe.pdf").
  if (!name || /[\p{Cc}\p{Cs}\u202a-\u202e\u2066-\u2069/\\]/u.test(name) || Buffer.byteLength(name) > maxFilenameBytes) {
    throw badRequest(
      `attachments: a filename must be 1 to ${maxFilenameBytes} bytes, with no path or control characters`,
    );
  }
  return name;
}

function readContentType(value: unknown): string {
  const type = (optionalString(value) ?? "").split(";")[0].trim().toLowerCase();
  if (!type) return "application/octet-stream";
  if (!/^[a-z0-9][a-z0-9!#$&^_.+-]*\/[a-z0-9][a-z0-9!#$&^_.+-]*$/.test(type)) {
    throw badRequest("attachments: contentType must be a MIME type such as application/pdf");
  }
  // MIME allows no base64 for these two (RFC 2045, 6.4), so they go as plain files.
  return /^(message|multipart)\//.test(type) ? "application/octet-stream" : type;
}

function tooLarge(): ProviderRequestError {
  return new ProviderRequestError(
    413,
    `Attachments can be ${megabytes(maxMailAttachmentBytes)} MB together. Nothing was sent.`,
  );
}

function megabytes(bytes: number): number {
  return Math.round(bytes / (1024 * 1024));
}

function badRequest(message: string): ProviderRequestError {
  return new ProviderRequestError(400, message);
}
