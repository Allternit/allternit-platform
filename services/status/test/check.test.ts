import { describe, expect, it } from "vitest";
import { boundFetcher } from "../src/check";

describe("boundFetcher", () => {
  it("sends a bound host through its service binding and others through the base fetch", async () => {
    const seen: string[] = [];
    const svc = { fetch: async (u: string) => (seen.push(`svc ${u}`), new Response("ok")) };
    const base = async (u: string) => (seen.push(`base ${u}`), new Response("page"));
    const f = boundFetcher({ "hooks.example.workers.dev": svc }, base);
    expect(await (await f("https://hooks.example.workers.dev/health")).text()).toBe("ok");
    expect(await (await f("https://allternit.com/")).text()).toBe("page");
    expect(seen).toEqual(["svc https://hooks.example.workers.dev/health", "base https://allternit.com/"]);
  });

  it("falls back to the base fetch when the binding is missing", async () => {
    const f = boundFetcher({ "hooks.example.workers.dev": undefined }, async () => new Response("base"));
    expect(await (await f("https://hooks.example.workers.dev/health")).text()).toBe("base");
  });
});
