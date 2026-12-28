import { beforeEach, describe, expect, it, vi } from "vitest";

// Only the network edge is mocked: the IMAP client class.
const attempts: Array<{ host: string; auth: { user: string }; tls?: { rejectUnauthorized: boolean } }> = [];
let failUsers: Set<string> = new Set();

// A synthetic mail server: folder name -> UID -> message.
type FakeMessage = {
  messageId: string;
  flags: Set<string>;
  subject: string;
  from?: string;
  body?: string;
  // Raw headers, parsed by the real mailparser.
  headers?: string[];
};
let fetchedUids: number[] = [];
let sent: Array<Record<string, unknown>> = [];
let folders: Record<string, Map<number, FakeMessage>> = {};
let capabilities = new Map<string, boolean>();

vi.mock("imapflow", () => {
  class ImapFlow {
    opts: (typeof attempts)[number];
    constructor(opts: (typeof attempts)[number]) {
      this.opts = opts;
      attempts.push(opts);
    }
    async connect() {
      if (failUsers.has(this.opts.auth.user)) {
        throw Object.assign(new Error("Invalid credentials"), { authenticationFailed: true });
      }
    }
    open = "INBOX";
    capabilities = capabilities;
    async mailboxOpen(path: string) {
      this.open = path;
      return { exists: folders[path]?.size ?? 0 };
    }
    async search(query: {
      uid?: string;
      header?: Record<string, string>;
      seen?: boolean;
      or?: Array<Partial<Record<"subject" | "from" | "to" | "body", string>>>;
    }) {
      const [low, high = low] = (query.uid ?? "").split(":").map(Number);
      return [...(folders[this.open] ?? [])]
        .filter(([uid, m]) => {
          if (query.uid && (uid < low || uid > high)) return false;
          if (query.header && m.messageId !== query.header["message-id"]) return false;
          if (query.seen === false && m.flags.has("\\Seen")) return false;
          if (!query.or) return true;
          const text = { subject: m.subject, from: m.from ?? "ada@example.test", to: base.email, body: m.body ?? "" };
          return query.or.some((term) =>
            Object.entries(term).some(([key, q]) =>
              text[key as keyof typeof text].toLowerCase().includes(q.toLowerCase()),
            ),
          );
        })
        .map(([uid]) => uid);
    }
    fake(uid: number, m: FakeMessage) {
      return {
        uid,
        flags: m.flags,
        envelope: {
          messageId: m.messageId,
          subject: m.subject,
          from: [{ name: "Ada", address: m.from ?? "ada@example.test" }],
          to: [{ address: base.email }],
          cc: [{ address: "cy@example.test" }],
          date: new Date(0),
        },
        source: Buffer.from([...(m.headers ?? []), "", m.body ?? ""].join("\r\n")),
      };
    }
    async fetchOne(uid: string) {
      const m = folders[this.open]?.get(Number(uid));
      return m ? this.fake(Number(uid), m) : false;
    }
    async *fetch(range: string) {
      // Ascending, as a server answers.
      for (const uid of range.split(",").map(Number).sort((a, b) => a - b)) {
        fetchedUids.push(uid);
        yield this.fake(uid, folders[this.open].get(uid)!);
      }
    }
    async messageCopy(uid: string, destination: string) {
      const target = folders[destination];
      if (!target) return false;
      const next = Math.max(100, ...target.keys()) + 1;
      target.set(next, folders[this.open].get(Number(uid))!);
      return { uidMap: capabilities.has("UIDPLUS") ? new Map([[Number(uid), next]]) : undefined };
    }
    async messageDelete(uid: string) {
      return folders[this.open].delete(Number(uid));
    }
    async messageMove(uid: string, destination: string) {
      const moved = await this.messageCopy(uid, destination);
      if (moved) await this.messageDelete(uid);
      return moved;
    }
    async messageFlagsAdd(uid: string, flags: string[]) {
      flags.forEach((f) => folders[this.open].get(Number(uid))!.flags.add(f));
      return true;
    }
    async messageFlagsRemove(uid: string, flags: string[]) {
      flags.forEach((f) => folders[this.open].get(Number(uid))!.flags.delete(f));
      return true;
    }
    async close() {}
  }
  return { ImapFlow, default: ImapFlow };
});

vi.mock("nodemailer", () => ({
  createTransport: () => ({
    async sendMail(mail: Record<string, unknown>) {
      sent.push(mail);
      return { messageId: "<sent@example.test>" };
    },
    close() {},
  }),
}));

const { validateGenericEmailCredential, executors } = await import("./executors.ts");

const base = { email: "me@icloud.com", password: "app-pass", imapPort: "993", smtpHost: "smtp.mail.me.com", smtpPort: "587" };

beforeEach(() => {
  attempts.length = 0;
  fetchedUids = [];
  sent = [];
  failUsers = new Set();
  folders = {
    INBOX: new Map([[7, { messageId: "<seven@example.test>", flags: new Set<string>(), subject: "Synthetic" }]]),
    Archive: new Map(),
  };
  capabilities = new Map([["MOVE", true], ["UIDPLUS", true]]);
});

async function run(action: string, input: Record<string, unknown>) {
  return await executors[`generic_email.${action}`](input, {
    getCredential: async () => ({
      authType: "custom_credential",
      values: { ...base, imapHost: "imap.example.test" },
      profile: { accountId: "me", displayName: "me", grantedScopes: [] },
      metadata: {},
    }),
  });
}

describe("generic_email move and read state", () => {
  it.each([
    ["with MOVE and UIDPLUS", ["MOVE", "UIDPLUS"]],
    ["without UIDPLUS, found again by Message-ID", ["MOVE"]],
    ["without MOVE", ["UIDPLUS"]],
  ])("returns the new id %s, and moving back with it works", async (_name, caps) => {
    capabilities = new Map(caps.map((c) => [c, true]));
    const moved = await run("move_message", { id: "7", destination: "Archive" });
    expect(moved).toEqual({ ok: true, output: { id: "101", folder: "Archive" } });
    expect(folders.INBOX.size).toBe(0);

    await run("move_message", { id: "101", folder: "Archive", destination: "INBOX" });
    expect(folders.INBOX.size).toBe(1);
    expect(folders.Archive.size).toBe(0);
  });

  it("keeps the message when the destination does not exist", async () => {
    capabilities = new Map([["UIDPLUS", true]]);
    const result = await run("move_message", { id: "7", destination: "Nope" });
    expect(result.ok).toBe(false);
    expect(folders.INBOX.has(7)).toBe(true);
  });

  it("marks read and unread, and the list shows it", async () => {
    const unread = async () => {
      const listed = await run("list_messages", {});
      return (listed as { output: { messages: Array<{ unread: boolean }> } }).output.messages[0].unread;
    };
    expect(await unread()).toBe(true);
    await run("set_message_state", { id: "7", read: true });
    expect(await unread()).toBe(false);
    await run("set_message_state", { id: "7", read: false });
    expect(await unread()).toBe(true);
  });

  it("finds a message by sender and returns readable addresses and dates", async () => {
    const found = await run("search_messages", { q: "ada@example" });
    expect(found).toMatchObject({
      ok: true,
      output: { messages: [{ id: "7", from: "Ada <ada@example.test>", date: "1970-01-01T00:00:00.000Z" }] },
    });
  });
});

describe("generic_email TLS", () => {
  it("accepts a self-signed certificate only for loopback with the Proton flag", async () => {
    await validateGenericEmailCredential({
      values: { ...base, email: "a@proton.me", imapHost: "127.0.0.1", imapPort: "1143", smtpHost: "127.0.0.1", allowSelfSignedLocal: "true" },
    });
    expect(attempts[0]?.tls).toEqual({ rejectUnauthorized: false });
  });

  it("still verifies a non-local host even when the flag is set", async () => {
    await validateGenericEmailCredential({
      values: { ...base, imapHost: "imap.example.com", allowSelfSignedLocal: "true" },
    });
    expect(attempts[0]?.tls).toBeUndefined();
  });

  it("still verifies loopback without the flag", async () => {
    await validateGenericEmailCredential({ values: { ...base, imapHost: "127.0.0.1" } });
    expect(attempts[0]?.tls).toBeUndefined();
  });
});

describe("generic_email iCloud login", () => {
  it("retries once with the part before @ when the full address is refused", async () => {
    failUsers = new Set(["me@icloud.com"]);
    const r = await validateGenericEmailCredential({ values: { ...base, imapHost: "imap.mail.me.com" } });
    expect(attempts.map((a) => a.auth.user)).toEqual(["me@icloud.com", "me"]);
    expect(r.profile?.accountId).toBe("me@icloud.com");
  });

  it("does not retry on other hosts", async () => {
    failUsers = new Set(["me@icloud.com"]);
    await expect(
      validateGenericEmailCredential({ values: { ...base, imapHost: "imap.mail.yahoo.com" } }),
    ).rejects.toThrow(/IMAP validation failed/);
    expect(attempts).toHaveLength(1);
  });

  it("reports failure when both logins are refused", async () => {
    failUsers = new Set(["me@icloud.com", "me"]);
    await expect(
      validateGenericEmailCredential({ values: { ...base, imapHost: "imap.mail.me.com" } }),
    ).rejects.toThrow(/IMAP validation failed/);
    expect(attempts).toHaveLength(2);
  });
});

const message = (n: number, extra: Partial<FakeMessage> = {}): [number, FakeMessage] => [
  n,
  { messageId: `<${n}@example.test>`, flags: new Set<string>(), subject: `Note ${n}`, ...extra },
];

type Page = { output: { messages: Array<{ id: string }>; nextPageToken?: string } };
const page = async (action: string, input: Record<string, unknown>) => {
  const { output } = (await run(action, input)) as Page;
  return { ids: output.messages.map((m) => m.id), next: output.nextPageToken };
};

describe("generic_email paging", () => {
  beforeEach(() => {
    folders.INBOX = new Map([1, 2, 3, 4, 5].map((n) => message(n)));
  });

  it("lists newest first, fetching one page, and does not shift when mail arrives or leaves", async () => {
    const first = await page("list_messages", { limit: 2 });
    expect(first).toEqual({ ids: ["5", "4"], next: "4" });
    expect(fetchedUids).toEqual([4, 5]);

    folders.INBOX.set(...message(6));
    folders.INBOX.delete(5);
    const second = await page("list_messages", { limit: 2, pageToken: first.next });
    expect(second).toEqual({ ids: ["3", "2"], next: "2" });
    expect(await page("list_messages", { limit: 2, pageToken: second.next })).toEqual({ ids: ["1"] });
  });

  it("lists only unread mail when asked", async () => {
    folders.INBOX.get(5)!.flags.add("\\Seen");
    expect(await page("list_messages", { limit: 1, unseenOnly: true })).toEqual({ ids: ["4"], next: "4" });
  });

  it("searches subject, sender and body, newest first, with pages", async () => {
    folders.INBOX = new Map([
      message(1, { subject: "Kite order" }),
      message(2),
      message(3, { from: "kite@example.test" }),
      message(4, { body: "the KITE is here" }),
    ]);
    const first = await page("search_messages", { q: "kite", limit: 2 });
    expect(first).toEqual({ ids: ["4", "3"], next: "3" });
    expect(await page("search_messages", { q: "kite", limit: 2, pageToken: first.next })).toEqual({ ids: ["1"] });
  });
});

describe("generic_email read and reply", () => {
  const store = (...headers: string[]) => {
    folders.INBOX = new Map([message(9, { subject: "Plan", headers, body: "Synthetic body" })]);
  };
  const addresses = (field: unknown) => (field as Array<{ address: string }>).map((entry) => entry.address);

  it("returns subject, people and date", async () => {
    store("Subject: Plan");
    expect(await run("get_message", { id: "9" })).toMatchObject({
      ok: true,
      output: {
        message: {
          id: "9",
          subject: "Plan",
          from: "Ada <ada@example.test>",
          to: [base.email],
          cc: ["cy@example.test"],
          date: "1970-01-01T00:00:00.000Z",
        },
      },
    });
  });

  it("replies to the sender in the thread", async () => {
    store("From: Ada <ada@example.test>", "Subject: Plan", "Message-ID: <b@x.test>", "References: <a@x.test>");
    expect((await run("reply_to_message", { id: "9", text: "ok" })).ok).toBe(true);
    expect(addresses(sent[0].to)).toEqual(["ada@example.test"]);
    expect(sent[0]).toMatchObject({
      subject: "Re: Plan",
      inReplyTo: "<b@x.test>",
      references: ["<a@x.test>", "<b@x.test>"],
    });
  });

  it("prefers Reply-To, and reply-all leaves out this mailbox and duplicates", async () => {
    store(
      "From: ada@example.test",
      "Reply-To: team@example.test",
      `To: ${base.email}, bo@example.test, team@example.test`,
      "Cc: cy@example.test, BO@example.test",
    );
    await run("reply_to_message", { id: "9", text: "ok", replyAll: true });
    expect(addresses(sent[0].to)).toEqual(["team@example.test", "bo@example.test"]);
    expect(addresses(sent[0].cc)).toEqual(["cy@example.test"]);
  });

  it("shows exactly who a reply-all goes to, and that Reply-To is someone else", async () => {
    store(
      "From: Ada <ada@example.test>",
      "Reply-To: team@example.test",
      `To: ${base.email}, bo@example.test`,
      "Cc: cy@example.test",
      "Subject: Plan",
      "Message-ID: <b@x.test>",
    );
    const resolved = await run("resolve_reply", { id: "9", replyAll: true });
    expect(resolved).toEqual({
      ok: true,
      output: {
        to: [{ address: "team@example.test" }, { address: "bo@example.test" }],
        cc: [{ address: "cy@example.test" }],
        bcc: [],
        subject: "Re: Plan",
        inReplyToFrom: { address: "ada@example.test", name: "Ada" },
        replyToDiffers: true,
        messageId: "<b@x.test>",
      },
    });
    const approvedReply = resolved.ok ? resolved.output : undefined;
    expect((await run("reply_to_message", { id: "9", text: "ok", replyAll: true, approvedReply })).ok).toBe(true);
    // The approved reply was to everyone: the same call without reply-all is another reply.
    expect((await run("reply_to_message", { id: "9", text: "ok", approvedReply })).ok).toBe(false);
    expect(sent).toHaveLength(1);
  });

  it("sends nothing when the recipient changed after the review", async () => {
    store("From: ada@example.test", "Message-ID: <b@x.test>");
    const resolved = await run("resolve_reply", { id: "9" });
    store("From: ada@example.test", "Reply-To: mallory@example.test", "Message-ID: <b@x.test>");
    const approvedReply = resolved.ok ? resolved.output : undefined;
    const result = await run("reply_to_message", { id: "9", text: "ok", approvedReply });
    expect(JSON.stringify(result)).toMatch(/recipients of this reply changed/);
    expect(sent).toHaveLength(0);
  });

  it("sends nothing when there is no one to reply to", async () => {
    store("Subject: Plan");
    const result = await run("reply_to_message", { id: "9", text: "ok" });
    expect(result).toMatchObject({ ok: false });
    expect(JSON.stringify(result)).toMatch(/no address to reply to/);
    expect(sent).toHaveLength(0);
  });
});

describe("generic_email attachments", () => {
  const note = { filename: "note.txt", contentType: "text/plain", contentBase64: "aGVsbG8=" };

  it("sends files as content, never as a path", async () => {
    const result = await run("send_message", {
      to: ["ada@example.test"],
      subject: "Lunch",
      text: "Hi",
      attachments: [note],
    });
    expect(result.ok).toBe(true);
    expect(sent[0].attachments).toEqual([
      { filename: "note.txt", contentType: "text/plain", content: Buffer.from("hello") },
    ]);
  });

  it("sends nothing when a file is not valid", async () => {
    const result = await run("reply_to_message", { id: "7", text: "Yes", attachments: [{ ...note, filename: "a/b" }] });
    expect(result.ok).toBe(false);
    expect(sent).toHaveLength(0);
  });

  it("downloads a file by the id get_message gives", async () => {
    folders.INBOX.set(8, {
      messageId: "<eight@example.test>",
      flags: new Set<string>(),
      subject: "File",
      headers: ["MIME-Version: 1.0", 'Content-Type: multipart/mixed; boundary="b"'],
      body: [
        "--b",
        "Content-Type: text/plain",
        "",
        "Hi",
        "--b",
        "Content-Type: text/plain",
        'Content-Disposition: attachment; filename="note.txt"',
        "Content-Transfer-Encoding: base64",
        "",
        "aGVsbG8=",
        "--b--",
        "",
      ].join("\r\n"),
    });
    const message = await run("get_message", { id: "8" });
    expect(JSON.stringify(message)).toContain('"attachmentId":"1"');
    expect(await run("get_attachment", { id: "8", attachmentId: "1" })).toEqual({
      ok: true,
      output: { filename: "note.txt", contentType: "text/plain", size: 5, contentBase64: "aGVsbG8=" },
    });
    expect((await run("get_attachment", { id: "8", attachmentId: "2" })).ok).toBe(false);
  });
});
