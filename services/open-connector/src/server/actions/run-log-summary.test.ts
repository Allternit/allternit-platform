import { describe, expect, it } from "vitest";

import { summarizeInputForRunLog } from "./run-log-summary.ts";

describe("run log input", () => {
  it.each(["gmail", "outlook", "generic_email"])("keeps no mail contents for %s", (service) => {
    const summary = summarizeInputForRunLog(service, {
      messageId: "m1",
      to: ["ada@example.test"],
      subject: "Secret plan",
      body: "The plan",
      query: "from:ada",
      attachments: [{ filename: "plan.pdf", contentBase64: "aGVsbG8=" }],
    });
    expect(summary).toEqual({
      messageId: "m1",
      to: "[not logged]",
      subject: "[not logged]",
      body: "[not logged]",
      query: "[not logged]",
      attachments: "[not logged]",
    });
  });

  it("leaves other services as they were", () => {
    expect(summarizeInputForRunLog("linear", { title: "Fix" })).toEqual({ title: "Fix" });
  });
});
