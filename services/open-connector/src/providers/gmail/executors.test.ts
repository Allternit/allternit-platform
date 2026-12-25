import { describe, expect, it } from "vitest";

import { gmailActionHandlers } from "./executors.ts";

// Only the network edge is faked: the Gmail API, with synthetic mail.
function gmail(answer: (url: URL) => unknown = () => ({ id: "sent", threadId: "t1" })) {
  const requests: Array<{ method: string; url: URL; contentType?: string; body: string }> = [];
  const fetcher = (async (url: string, init: RequestInit = {}) => {
    const headers = init.headers as Record<string, string>;
    requests.push({
      method: init.method ?? "GET",
      url: new URL(url),
      contentType: headers["content-type"],
      body: init.body ? Buffer.from(init.body as string).toString() : "",
    });
    return new Response(JSON.stringify(answer(new URL(url))));
  }) as typeof fetch;
  return { requests, deps: { userId: "me", accessToken: "synthetic", fetcher } };
}

const note = { filename: "note.txt", contentType: "text/plain", contentBase64: "aGVsbG8=" };
const mail = { recipientEmail: "ada@example.test", subject: "Lunch", body: "Hi" };

describe("gmail attachments", () => {
  it("uploads a message with files as one multipart message", async () => {
    const { requests, deps } = gmail();
    await gmailActionHandlers.send_email({ ...mail, attachments: [note, { ...note, filename: "r\u00e9sum\u00e9.txt" }] }, deps);
    expect(requests).toHaveLength(1);
    expect(requests[0].url.pathname).toBe("/upload/gmail/v1/users/me/messages/send");
    expect(requests[0].contentType).toMatch(/^multipart\/related; boundary=/);
    expect(requests[0].body).toContain("Content-Type: multipart/mixed; boundary=");
    expect(requests[0].body).toContain('Content-Disposition: attachment; filename="note.txt"');
    expect(requests[0].body).toContain("filename*=UTF-8''r%C3%A9sum%C3%A9.txt");
    expect(requests[0].body).toContain("aGVsbG8=");
  });

  it("keeps a reply with files in its thread", async () => {
    const { requests, deps } = gmail((url) =>
      url.pathname.endsWith("/send")
        ? { id: "sent", threadId: "t1" }
        : { id: "m1", threadId: "t1", payload: { headers: [{ name: "From", value: "ada@example.test" }] } },
    );
    await gmailActionHandlers.reply_email({ threadId: "t1", messageId: "m1", body: "Yes", attachments: [note] }, deps);
    expect(requests.at(-1)?.body).toContain('{"threadId":"t1"}');
  });

  it("sends nothing when a file is not acceptable", async () => {
    const { requests, deps } = gmail();
    for (const file of [
      { ...note, filename: "../note.txt" },
      { ...note, filename: "a\r\nBcc: x@example.test" },
      { ...note, contentType: "text/plain\r\nX: y" },
      { ...note, contentBase64: "not base64!" },
    ]) {
      await expect(gmailActionHandlers.send_email({ ...mail, attachments: [file] }, deps)).rejects.toMatchObject({
        status: 400,
      });
    }
    const half = { ...note, contentBase64: "A".repeat(18 * 1024 * 1024) };
    await expect(gmailActionHandlers.send_email({ ...mail, attachments: [half, half] }, deps)).rejects.toMatchObject({
      status: 413,
      message: "Attachments can be 25 MB together. Nothing was sent.",
    });
    expect(requests).toHaveLength(0);
  });

  it("does not let a line break in a value add a header", async () => {
    const { requests, deps } = gmail();
    await gmailActionHandlers.send_email({ ...mail, subject: "Hi\r\nBcc: hidden@example.test" }, deps);
    const raw = Buffer.from(JSON.parse(requests[0].body).raw, "base64url").toString();
    expect(raw).not.toMatch(/^Bcc:/m);
  });

  it("downloads by part id, whatever token Gmail gives this time", async () => {
    let read = 0;
    const { requests, deps } = gmail((url) => {
      if (url.pathname.includes("/attachments/")) return { data: Buffer.from("hello").toString("base64url"), size: 5 };
      read += 1;
      const body = { attachmentId: `token-${read}`, size: 5 };
      return { id: "m1", payload: { parts: [{ partId: "1", filename: "note.txt", mimeType: "text/plain", body }] } };
    });
    for (const token of ["token-1", "token-2"]) {
      const file = await gmailActionHandlers.get_attachment({ messageId: "m1", attachmentId: "1" }, deps);
      expect(file).toEqual({ filename: "note.txt", contentType: "text/plain", size: 5, contentBase64: "aGVsbG8=" });
      expect(requests.at(-1)?.url.pathname).toBe(`/gmail/v1/users/me/messages/m1/attachments/${token}`);
    }
    expect(requests.every((request) => request.method === "GET")).toBe(true);
    await expect(
      gmailActionHandlers.get_attachment({ messageId: "m1", attachmentId: "9" }, deps),
    ).rejects.toMatchObject({ status: 404 });
  });
});

describe("gmail replies", () => {
  const original = (id: string, ...headers: Array<[string, string]>) => ({
    id,
    threadId: "t1",
    payload: { headers: headers.map(([name, value]) => ({ name, value })) },
  });
  // The thread and its last message are the same here; `messages` can grow during a test.
  function mailbox(...messages: Array<ReturnType<typeof original>>) {
    const fake = gmail((url) => {
      if (url.pathname.endsWith("/send")) return { id: "sent", threadId: "t1" };
      if (url.pathname.includes("/threads/")) return { id: "t1", messages };
      return messages.find((message) => url.pathname.endsWith(`/${message.id}`));
    });
    const sends = () => fake.requests.filter((request) => request.url.pathname.endsWith("/send"));
    const raw = () => Buffer.from(JSON.parse(sends()[0].body).raw, "base64url").toString();
    return { ...fake, messages, sends, raw };
  }
  const first = original("m1", ["From", "Ann <ann@example.test>"], ["Subject", "Plan"]);
  const redirected = original(
    "m1",
    ["From", "Ann <ann@example.test>"],
    ["Reply-To", '"ann@example.test" <billing@example.test>'],
    ["Subject", "Plan"],
  );

  it("shows a Reply-To that is not the sender, and sends to exactly that", async () => {
    const { deps, raw } = mailbox(redirected);
    const reply = await gmailActionHandlers.resolve_reply({ threadId: "t1", messageId: "m1" }, deps);
    expect(reply).toEqual({
      to: [{ address: "billing@example.test", name: "ann@example.test" }],
      cc: [],
      bcc: [],
      subject: "Re: Plan",
      inReplyToFrom: { address: "ann@example.test", name: "Ann" },
      replyToDiffers: true,
      messageId: "m1",
    });
    await gmailActionHandlers.reply_email({ threadId: "t1", messageId: "m1", body: "Yes", approvedReply: reply }, deps);
    expect(raw()).toMatch(/^To: "ann@example.test" <billing@example.test>\r$/m);
  });

  it("does not send a thread reply when a new last message changes who gets it", async () => {
    const { deps, messages, sends } = mailbox(first);
    const approvedReply = await gmailActionHandlers.resolve_reply({ threadId: "t1" }, deps);
    messages.push(original("m2", ["From", "mallory@example.test"], ["Subject", "Plan"]));
    await expect(
      gmailActionHandlers.reply_to_thread({ threadId: "t1", body: "Yes", approvedReply }, deps),
    ).rejects.toMatchObject({ status: 409 });
    expect(sends()).toHaveLength(0);
  });

  it("shows the recipients the caller names for a thread reply", async () => {
    const { deps } = mailbox(redirected);
    const input = { threadId: "t1", to: "bo@example.test", bcc: ["cy@example.test"] };
    expect(await gmailActionHandlers.resolve_reply(input, deps)).toMatchObject({
      to: [{ address: "bo@example.test" }],
      bcc: [{ address: "cy@example.test" }],
      replyToDiffers: false,
    });
  });

  it("refuses an address it cannot read, or none", async () => {
    for (const from of ["Ann <a@b@example.test>", "undisclosed", ""]) {
      const { deps, sends } = mailbox(original("m1", ["From", from]));
      await expect(
        gmailActionHandlers.reply_email({ threadId: "t1", messageId: "m1", body: "Yes" }, deps),
      ).rejects.toMatchObject({ status: 400 });
      expect(sends()).toHaveLength(0);
    }
  });
});
