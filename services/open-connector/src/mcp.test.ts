import type { IConnectionStore, StoredConnection } from "./connection-service.ts";
import type {
  ActionDefinition,
  ActionExecutor,
  ProviderDefinition,
  ProviderExecutors,
  ResolvedCredential,
} from "./core/types.ts";
import type { IProviderLoader } from "./providers/provider-loader.ts";
import type { IRunLogStore, RunLogPage } from "./server/storage/runtime-store.ts";
import type { Server } from "node:http";

import { Client } from "@modelcontextprotocol/client";
import { InMemoryTransport } from "@modelcontextprotocol/server";
import { createServer } from "node:http";
import { afterAll, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { createCatalogStore } from "./catalog-store.ts";
import { ConnectionService } from "./connection-service.ts";
import { createMcpServer } from "./mcp.ts";
import { defineProviderExecutors } from "./providers/provider-runtime.ts";
import { ActionRunner } from "./server/actions/action-runner.ts";

const echoAction: ActionDefinition = {
  id: "example.echo",
  service: "example",
  name: "echo",
  description: "Echo input.",
  requiredScopes: [],
  providerPermissions: [],
  inputSchema: {
    type: "object",
    properties: {
      message: { type: "string" },
    },
    required: ["message"],
    additionalProperties: false,
  },
  outputSchema: { type: "object" },
};

const exampleProvider: ProviderDefinition = {
  service: "example",
  displayName: "Example",
  categories: ["Developer Tools"],
  authTypes: ["no_auth"],
  auth: [{ type: "no_auth" }],
  actions: [echoAction],
};

// Actions that talk to a real local HTTP server, so tests count requests at the
// HTTP edge instead of mocking our own code.
const httpActionNames = [
  "get_thing",
  "get_slow",
  "post_via_fetcher",
  "post_via_fetch",
  "override_via_fetch",
  "delete_via_get",
] as const;

const httpProvider: ProviderDefinition = {
  service: "httptest",
  displayName: "HTTP Test",
  categories: ["Developer Tools"],
  authTypes: ["no_auth"],
  auth: [{ type: "no_auth" }],
  actions: httpActionNames.map((name) => ({
    id: `httptest.${name}`,
    service: "httptest",
    name,
    description: `HTTP test action ${name}.`,
    requiredScopes: [],
    providerPermissions: [],
    inputSchema: {
      type: "object",
      properties: { baseUrl: { type: "string" } },
      required: ["baseUrl"],
      additionalProperties: false,
    },
    outputSchema: { type: "object" },
  })),
};

// "pushover" is on the generated read_action refusal list (it opens a WebSocket).
const refusedProvider: ProviderDefinition = {
  service: "pushover",
  displayName: "Pushover",
  categories: ["Communication"],
  authTypes: ["no_auth"],
  auth: [{ type: "no_auth" }],
  actions: [{ ...echoAction, id: "pushover.echo", service: "pushover" }],
};

const httpExecutors: ProviderExecutors = defineProviderExecutors<{ fetcher: typeof fetch }>({
  service: "httptest",
  createContext: (_context, fetcher) => ({ fetcher }),
  handlers: {
    async get_thing(input, { fetcher }) {
      return (await fetcher(`${String(input.baseUrl)}/thing`)).json();
    },
    async get_slow(input, { fetcher }) {
      return (await fetcher(`${String(input.baseUrl)}/slow`)).json();
    },
    async post_via_fetcher(input, { fetcher }) {
      return (await fetcher(`${String(input.baseUrl)}/write`, { method: "POST", body: "{}" })).json();
    },
    async post_via_fetch(input) {
      return (await fetch(`${String(input.baseUrl)}/write`, { method: "POST", body: "{}" })).json();
    },
    async delete_via_get(input, { fetcher }) {
      return (await fetcher(`${String(input.baseUrl)}/delete`)).json();
    },
    async override_via_fetch(input) {
      const response = await fetch(`${String(input.baseUrl)}/thing`, {
        headers: { "X-HTTP-Method-Override": "DELETE" },
      });
      return response.json();
    },
  },
});

interface SeenRequest {
  method: string;
  path: string;
}

let httpServer: Server;
let baseUrl = "";
let seen: SeenRequest[] = [];
let releaseSlow: (() => void) | undefined;

beforeAll(async () => {
  httpServer = createServer((request, response) => {
    seen.push({ method: request.method ?? "", path: request.url ?? "" });
    const reply = () => {
      response.setHeader("content-type", "application/json");
      response.end(JSON.stringify({ method: request.method, path: request.url }));
    };
    if (request.method === "POST") {
      releaseSlow?.();
    }
    if (request.url === "/slow") {
      // Hold the read open until a concurrent POST arrives (or 2 s pass).
      const timer = setTimeout(reply, 2000);
      releaseSlow = () => {
        clearTimeout(timer);
        reply();
      };
      return;
    }
    reply();
  });
  await new Promise<void>((resolve) => httpServer.listen(0, "127.0.0.1", resolve));
  const address = httpServer.address();
  baseUrl = `http://127.0.0.1:${typeof address === "object" && address ? address.port : 0}`;
});

afterAll(async () => {
  await new Promise<void>((resolve) => httpServer.close(() => resolve()));
});

beforeEach(() => {
  seen = [];
  releaseSlow = undefined;
});

describe("MCP server", () => {
  it("lists the discovery tools through the MCP protocol", async () => {
    await withMcpClient(async (client) => {
      const result = await client.listTools();

      expect(result.tools.map((tool) => tool.name)).toEqual([
        "list_apps",
        "search_actions",
        "get_action_guide",
        "read_action",
        "execute_action",
      ]);
    });
  });

  it("marks the four read tools readOnlyHint and leaves execute_action unmarked", async () => {
    await withMcpClient(async (client) => {
      const { tools } = await client.listTools();
      const readOnly = Object.fromEntries(tools.map((tool) => [tool.name, tool.annotations?.readOnlyHint === true]));

      expect(readOnly).toEqual({
        list_apps: true,
        search_actions: true,
        get_action_guide: true,
        read_action: true,
        execute_action: false,
      });
    });
  });

  it("read_action returns data from a GET action", async () => {
    await withMcpClient(async (client) => {
      const result = await client.callTool({
        name: "read_action",
        arguments: { actionId: "httptest.get_thing", input: { baseUrl } },
      });

      expect(result.isError).toBeUndefined();
      expect(result.structuredContent).toEqual({ ok: true, data: { method: "GET", path: "/thing" } });
      expect(seen).toEqual([{ method: "GET", path: "/thing" }]);
    });
  });

  it("read_action refuses a POST through context.fetcher before it is sent", async () => {
    await withMcpClient(async (client) => {
      const result = await client.callTool({
        name: "read_action",
        arguments: { actionId: "httptest.post_via_fetcher", input: { baseUrl } },
      });

      expect(result.isError).toBe(true);
      expect(result.structuredContent).toMatchObject({
        ok: false,
        error: {
          code: "read_only_refused",
          message: `read_action refuses POST ${new URL(baseUrl).host}: this action writes; use execute_action through an approval`,
        },
      });
      expect(seen).toEqual([]);
    });
  });

  it("read_action refuses a POST through a direct fetch() call before it is sent", async () => {
    await withMcpClient(async (client) => {
      const result = await client.callTool({
        name: "read_action",
        arguments: { actionId: "httptest.post_via_fetch", input: { baseUrl } },
      });

      expect(result.isError).toBe(true);
      expect(result.structuredContent).toMatchObject({ ok: false, error: { code: "read_only_refused" } });
      expect(seen).toEqual([]);
    });
  });

  it("read_action refuses a GET that carries a method-override header", async () => {
    await withMcpClient(async (client) => {
      const result = await client.callTool({
        name: "read_action",
        arguments: { actionId: "httptest.override_via_fetch", input: { baseUrl } },
      });

      expect(result.structuredContent).toMatchObject({
        ok: false,
        error: { code: "read_only_refused", message: expect.stringContaining("refuses DELETE") },
      });
      expect(seen).toEqual([]);
    });
  });

  it("read_action refuses an action named after a change, even when it only sends GET", async () => {
    await withMcpClient(async (client) => {
      const result = await client.callTool({
        name: "read_action",
        arguments: { actionId: "httptest.delete_via_get", input: { baseUrl } },
      });

      expect(result.structuredContent).toMatchObject({ ok: false, error: { code: "read_only_refused" } });
      expect(seen).toEqual([]);
    });
  });

  it("does not block an execute_action POST that runs while a read_action is in flight", async () => {
    await withMcpClient(async (client) => {
      const read = client.callTool({
        name: "read_action",
        arguments: { actionId: "httptest.get_slow", input: { baseUrl } },
      });
      // Wait until the read's GET is held open by the server, then POST outside the read scope.
      await expect.poll(() => seen.length).toBe(1);
      const write = await client.callTool({
        name: "execute_action",
        arguments: { actionId: "httptest.post_via_fetch", input: { baseUrl } },
      });

      expect(write.isError).toBeUndefined();
      expect(write.structuredContent).toEqual({ ok: true, data: { method: "POST", path: "/write" } });
      expect((await read).structuredContent).toEqual({ ok: true, data: { method: "GET", path: "/slow" } });
      expect(seen).toEqual([
        { method: "GET", path: "/slow" },
        { method: "POST", path: "/write" },
      ]);
    });
  });

  it("read_action refuses providers on the generated transport list without running them", async () => {
    await withMcpClient(async (client) => {
      const result = await client.callTool({
        name: "read_action",
        arguments: { actionId: "pushover.echo", input: { message: "hello" } },
      });
      const run = await client.callTool({
        name: "execute_action",
        arguments: { actionId: "pushover.echo", input: { message: "hello" } },
      });

      expect(result.structuredContent).toMatchObject({
        ok: false,
        error: { code: "read_only_refused", message: expect.stringContaining("not readable safely") },
      });
      expect(run.structuredContent).toEqual({ ok: true, data: { message: "hello" } });
    });
  });

  it("publishes server instructions through MCP initialization", async () => {
    await withMcpClient(async (client) => {
      const instructions = client.getInstructions();

      expect(instructions).toBeTypeOf("string");
      expect(instructions).toContain("Start with list_apps or search_actions.");
      expect(instructions).toContain("Call get_action_guide before execute_action");
    });
  });

  it("returns structured content for action search and execution", async () => {
    await withMcpClient(async (client) => {
      const search = await client.callTool({
        name: "search_actions",
        arguments: { query: "echo", service: "example", limit: 1 },
      });
      const run = await client.callTool({
        name: "execute_action",
        arguments: { actionId: "example.echo", input: { message: "hello" } },
      });

      expect(search.isError).toBeUndefined();
      expect(search.structuredContent).toMatchObject({
        ok: true,
        data: [
          {
            id: "example.echo",
            service: "example",
          },
        ],
      });
      expect(run.isError).toBeUndefined();
      expect(run.structuredContent).toEqual({
        ok: true,
        data: {
          message: "hello",
        },
      });
    });
  });

  it("marks action execution failures as MCP tool errors", async () => {
    await withMcpClient(async (client) => {
      const result = await client.callTool({
        name: "execute_action",
        arguments: { actionId: "example.echo", input: {} },
      });

      expect(result.isError).toBe(true);
      expect(result.structuredContent).toMatchObject({
        ok: false,
        error: {
          code: "invalid_input",
          message: "Action input does not match the action schema.",
        },
      });
    });
  });

  it("marks unknown action guides as MCP tool errors", async () => {
    await withMcpClient(async (client) => {
      const result = await client.callTool({
        name: "get_action_guide",
        arguments: { actionId: "example.missing" },
      });

      expect(result.isError).toBe(true);
      expect(result.structuredContent).toEqual({
        ok: false,
        error: {
          code: "unknown_action",
          message: "Unknown action: example.missing",
        },
      });
    });
  });
});

async function withMcpClient(run: (client: Client) => Promise<void>): Promise<void> {
  const catalog = createCatalogStore([exampleProvider, httpProvider, refusedProvider], {
    executableActionIds: ["example.echo", "pushover.echo", ...httpActionNames.map((name) => `httptest.${name}`)],
  });
  const providerLoader = new EchoProviderLoader();
  const connections = new ConnectionService({
    catalog,
    providerLoader,
    store: new MemoryConnectionStore(),
  });
  const actions = new ActionRunner({
    catalog,
    providerLoader,
    connections,
    runs: new MemoryRunLogStore(),
  });
  const server = createMcpServer({
    catalog,
    providerLoader,
    connections,
    actions,
  });
  const client = new Client({ name: "mcp-test", version: "0.0.0" });
  const [clientTransport, serverTransport] = InMemoryTransport.createLinkedPair();

  await server.connect(serverTransport);
  await client.connect(clientTransport);
  try {
    await run(client);
  } finally {
    await client.close();
  }
}

class EchoProviderLoader implements IProviderLoader {
  async loadActionExecutor(service: string, actionId: string): Promise<ActionExecutor | undefined> {
    if (service === "httptest") {
      return httpExecutors[actionId as `httptest.${string}`];
    }
    return async (input) => ({ ok: true, output: input });
  }

  async loadProxyExecutor(): Promise<undefined> {
    return undefined;
  }

  async loadCredentialValidators(): Promise<undefined> {
    return undefined;
  }
}

class MemoryConnectionStore implements IConnectionStore {
  async get(): Promise<ResolvedCredential | undefined> {
    return undefined;
  }

  async set(): Promise<void> {}

  async delete(): Promise<void> {}

  async list(): Promise<StoredConnection[]> {
    return [];
  }
}

class MemoryRunLogStore implements IRunLogStore {
  async add(): Promise<void> {}

  async list(): Promise<RunLogPage> {
    return { items: [] };
  }
}
