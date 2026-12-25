import { beforeEach, describe, expect, it, vi } from "vitest";

// Only the network edge is mocked: the IMAP client class.
const attempts: Array<{ host: string; auth: { user: string }; tls?: { rejectUnauthorized: boolean } }> = [];
let failUsers: Set<string> = new Set();

// A synthetic mail server: folder name -> UID -> message.
type FakeMessage = { messageId: string; flags: Set<string>; subject: string };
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
    async search(query: { uid?: string; header?: Record<string, string> }) {
      return [...(folders[this.open] ?? [])]
        .filter(([uid, m]) => (query.uid ? uid === Number(query.uid) : m.messageId === query.header?.["message-id"]))
        .map(([uid]) => uid);
    }
    async fetchOne(uid: string) {
      const m = folders[this.open]?.get(Number(uid));
      return m ? { uid: Number(uid), envelope: { messageId: m.messageId } } : false;
    }
    async *fetch() {
      for (const [uid, m] of folders[this.open] ?? []) {
        yield {
          uid,
          flags: m.flags,
          envelope: { subject: m.subject, from: [{ name: "Ada", address: "ada@example.test" }], date: new Date(0) },
        };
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

const { validateGenericEmailCredential, executors } = await import("./executors.ts");

const base = { email: "me@icloud.com", password: "app-pass", imapPort: "993", smtpHost: "smtp.mail.me.com", smtpPort: "587" };

beforeEach(() => {
  attempts.length = 0;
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
