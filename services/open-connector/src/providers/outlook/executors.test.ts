import { describe, expect, it } from "vitest";

import { outlookActionHandlers } from "./executors.ts";

// Only the network edge is faked: Microsoft Graph, with synthetic mail.
function graph(body: unknown = {}, status = 200) {
  const requests: Array<{ method: string; url: URL; body?: unknown }> = [];
  const fetcher = (async (url: string, init: RequestInit) => {
    requests.push({
      method: String(init.method),
      url: new URL(url),
      body: init.body ? JSON.parse(String(init.body)) : undefined,
    });
    return new Response(JSON.stringify(body), { status });
  }) as typeof fetch;
  return { requests, deps: { accessToken: "synthetic", fetcher } };
}

describe("outlook mail actions", () => {
  it("searches with a quoted, escaped $search", async () => {
    const { requests, deps } = graph({ value: [{ id: "m1" }] });
    const result = await outlookActionHandlers.list_messages({ search: 'the "big" plan' }, deps);
    expect(requests[0].url.searchParams.get("$search")).toBe('"the \\"big\\" plan"');
    expect(result).toEqual({ messages: [{ id: "m1" }], nextLink: null });
  });

  it("refuses search together with a filter", async () => {
    const { requests, deps } = graph();
    await expect(
      outlookActionHandlers.list_messages({ search: "plan", filter: "isRead eq false" }, deps),
    ).rejects.toThrow(/cannot be combined/);
    expect(requests).toHaveLength(0);
  });

  it("returns the new id after a move", async () => {
    const { requests, deps } = graph({ id: "new-id", parentFolderId: "archive-folder" }, 201);
    const result = await outlookActionHandlers.move_message({ messageId: "a/b=", destinationFolderId: "archive" }, deps);
    expect(result).toEqual({ id: "new-id", parentFolderId: "archive-folder" });
    expect(requests[0].method).toBe("POST");
    expect(requests[0].url.pathname).toBe("/v1.0/me/messages/a%2Fb%3D/move");
    expect(requests[0].body).toEqual({ destinationId: "archive" });
  });

  it("sets read and flag state", async () => {
    const { requests, deps } = graph();
    const result = await outlookActionHandlers.set_message_state({ messageId: "m1", read: false, flagged: true }, deps);
    expect(result).toEqual({ id: "m1", read: false, flagged: true });
    expect(requests[0].method).toBe("PATCH");
    expect(requests[0].body).toEqual({ isRead: false, flag: { flagStatus: "flagged" } });
  });

  it("changes nothing when no state is given", async () => {
    const { requests, deps } = graph();
    await expect(outlookActionHandlers.set_message_state({ messageId: "m1" }, deps)).rejects.toThrow(/required/);
    expect(requests).toHaveLength(0);
  });
});

describe("outlook attachments", () => {
  const mb = 1024 * 1024;
  const file = (size: number) => ({
    filename: "plan.pdf",
    contentType: "application/pdf",
    contentBase64: Buffer.alloc(size, 1).toString("base64"),
  });
  const mail = { toRecipients: [{ address: "ada@example.test" }], subject: "Plan", body: "Hi" };

  // Graph and its upload host. `fail` answers the matching call with an error.
  function server(fail?: { path: RegExp; status: number }, uploadUrl = "https://outlook.office.com/upload/1") {
    const calls: Array<{ name: string; headers: Record<string, string>; size: number }> = [];
    const fetcher = (async (input: string, init: RequestInit = {}) => {
      const url = new URL(input);
      const name = `${init.method ?? "GET"} ${url.pathname}`;
      const size = init.body ? Buffer.from(init.body as string).length : 0;
      calls.push({ name, headers: init.headers as Record<string, string>, size });
      if (fail?.path.test(name)) {
        return new Response(JSON.stringify({ error: { code: "x", message: "synthetic" } }), { status: fail.status });
      }
      if (name.endsWith("/createUploadSession")) return Response.json({ uploadUrl });
      if (name.endsWith("/$value")) return new Response("hello");
      if (name === "GET /v1.0/me/messages/m1/attachments/a1") {
        return Response.json({
          "@odata.type": "#microsoft.graph.fileAttachment",
          id: "a1",
          name: "note.txt",
          contentType: "text/plain",
          size: 200,
        });
      }
      return Response.json({ id: "draft-1" });
    }) as typeof fetch;
    return { calls, names: () => calls.map((call) => call.name), deps: { accessToken: "synthetic", fetcher } };
  }

  it("sends small files in one request", async () => {
    const { names, deps } = server();
    await outlookActionHandlers.send_email({ ...mail, attachments: [file(1000)] }, deps);
    expect(names()).toEqual(["POST /v1.0/me/sendMail"]);
  });

  it("sends large files through a draft, without the token on the upload address", async () => {
    const { calls, names, deps } = server();
    await outlookActionHandlers.send_email({ ...mail, attachments: [file(1000), file(7 * mb)] }, deps);
    expect(names()).toEqual([
      "POST /v1.0/me/messages",
      "POST /v1.0/me/messages/draft-1/attachments",
      "POST /v1.0/me/messages/draft-1/attachments/createUploadSession",
      "PUT /upload/1",
      "PUT /upload/1",
      "PUT /upload/1",
      "POST /v1.0/me/messages/draft-1/send",
    ]);
    const puts = calls.filter((call) => call.name.startsWith("PUT"));
    expect(puts.map((put) => put.headers["content-range"])).toEqual([
      `bytes 0-${3 * mb - 1}/${7 * mb}`,
      `bytes ${3 * mb}-${6 * mb - 1}/${7 * mb}`,
      `bytes ${6 * mb}-${7 * mb - 1}/${7 * mb}`,
    ]);
    expect(puts.every((put) => !("authorization" in put.headers))).toBe(true);
  });

  it.each([
    ["the upload fails", { path: /^PUT/, status: 503 }, undefined],
    ["the upload address is not Microsoft's", undefined, "https://example.test/upload"],
  ])("sends nothing and removes the draft when %s", async (_name, fail, uploadUrl) => {
    const { names, deps } = server(fail, uploadUrl);
    await expect(
      outlookActionHandlers.send_email({ ...mail, attachments: [file(4 * mb)] }, deps),
    ).rejects.toMatchObject({ status: 409, message: expect.stringContaining("Nothing was sent.") });
    expect(names()).not.toContain("POST /v1.0/me/messages/draft-1/send");
    expect(names().some((name) => name.includes("example.test"))).toBe(false);
    expect(names().at(-1)).toBe("DELETE /v1.0/me/messages/draft-1");
  });

  it("keeps the draft when the send itself may have gone out", async () => {
    const { names, deps } = server({ path: /\/send$/, status: 503 });
    await expect(
      outlookActionHandlers.send_email({ ...mail, attachments: [file(4 * mb)] }, deps),
    ).rejects.toThrow();
    expect(names().at(-1)).toBe("POST /v1.0/me/messages/draft-1/send");
  });

  it("downloads a file with reads only", async () => {
    const { names, deps } = server();
    const result = await outlookActionHandlers.get_attachment({ messageId: "m1", attachmentId: "a1" }, deps);
    expect(result).toEqual({ filename: "note.txt", contentType: "text/plain", size: 5, contentBase64: "aGVsbG8=" });
    expect(names().every((name) => name.startsWith("GET "))).toBe(true);
  });
});

describe("outlook replies", () => {
  const person = (address: string, name = address) => ({ emailAddress: { address, name } });

  // Graph with one message to answer. `keep` changes what it stores on the reply draft.
  function server(keep = (body: Record<string, unknown>) => body) {
    const original = {
      subject: "Plan",
      from: person("ann@example.test", "Ann"),
      replyTo: [] as Array<ReturnType<typeof person>>,
    };
    const calls: Array<{ name: string; body: Record<string, unknown> }> = [];
    const fetcher = (async (input: string, init: RequestInit = {}) => {
      const name = `${init.method ?? "GET"} ${new URL(input).pathname.replace("/v1.0/me/messages/", "")}`;
      const body = init.body ? JSON.parse(String(init.body)) : {};
      calls.push({ name, body });
      if (name === "GET m1") return Response.json(original);
      if (name.startsWith("PATCH")) return Response.json(keep(body));
      return Response.json({ id: "draft-1" });
    }) as typeof fetch;
    return { original, calls, names: () => calls.map((call) => call.name), deps: { accessToken: "synthetic", fetcher } };
  }
  const input = { messageId: "m1", ccRecipients: [{ address: "cy@example.test" }] };

  it("shows a Reply-To that is not the sender, and puts exactly that on the reply", async () => {
    const { original, calls, names, deps } = server();
    original.replyTo = [person("billing@example.test", "Ann")];
    const approvedReply = await outlookActionHandlers.resolve_reply(input, deps);
    expect(approvedReply).toEqual({
      to: [{ address: "billing@example.test", name: "Ann" }],
      cc: [{ address: "cy@example.test" }],
      bcc: [],
      subject: "Re: Plan",
      inReplyToFrom: { address: "ann@example.test", name: "Ann" },
      replyToDiffers: true,
      messageId: "m1",
    });
    await outlookActionHandlers.reply_email({ ...input, comment: "Yes", approvedReply }, deps);
    expect(names().slice(1)).toEqual(["GET m1", "POST m1/createReply", "PATCH draft-1", "POST draft-1/send"]);
    expect(calls[3].body).toEqual({
      toRecipients: [person("billing@example.test", "Ann")],
      ccRecipients: [{ emailAddress: { address: "cy@example.test" } }],
      bccRecipients: [],
      subject: "Re: Plan",
    });
  });

  it("sends nothing when the recipient changed after the review", async () => {
    const { original, names, deps } = server();
    const approvedReply = await outlookActionHandlers.resolve_reply(input, deps);
    original.replyTo = [person("mallory@example.test")];
    await expect(
      outlookActionHandlers.reply_email({ ...input, comment: "Yes", approvedReply }, deps),
    ).rejects.toMatchObject({ status: 409 });
    expect(names().every((name) => name === "GET m1")).toBe(true);
  });

  it("sends nothing when Outlook adds a recipient to the draft", async () => {
    const { names, deps } = server((body) => ({ ...body, bccRecipients: [person("extra@example.test")] }));
    await expect(outlookActionHandlers.reply_email({ ...input, comment: "Yes" }, deps)).rejects.toMatchObject({
      status: 409,
    });
    expect(names()).not.toContain("POST draft-1/send");
    expect(names().at(-1)).toBe("DELETE draft-1");
  });
});
