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
