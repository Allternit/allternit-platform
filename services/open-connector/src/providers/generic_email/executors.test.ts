import { beforeEach, describe, expect, it, vi } from "vitest";

// Only the network edge is mocked: the IMAP client class.
const attempts: Array<{ host: string; auth: { user: string }; tls?: { rejectUnauthorized: boolean } }> = [];
let failUsers: Set<string> = new Set();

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
    async mailboxOpen() {
      return { exists: 0 };
    }
    async close() {}
  }
  return { ImapFlow, default: ImapFlow };
});

const { validateGenericEmailCredential } = await import("./executors.ts");

const base = { email: "me@icloud.com", password: "app-pass", imapPort: "993", smtpHost: "smtp.mail.me.com", smtpPort: "587" };

beforeEach(() => {
  attempts.length = 0;
  failUsers = new Set();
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
