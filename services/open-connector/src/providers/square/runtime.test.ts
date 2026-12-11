import { describe, expect, it } from "vitest";
import { squareActionHandlers, validateSquareCredential } from "./runtime.ts";
import { credentialValidators } from "./executors.ts";
import { provider } from "./definition.ts";

describe("Square hosted checkout", () => {
  it("sends a fixed-price quick pay with the stable request key, never a payment charge", async () => {
    const context = {
      apiKey: "sandbox-only-test-token",
      fetcher: (async (url: RequestInfo | URL, init?: RequestInit) => {
        expect(String(url)).toMatch(/\/v2\/online-checkout\/payment-links$/);
        expect(init?.method).toBe("POST");
        expect(JSON.parse(String(init?.body))).toEqual({
          idempotency_key: "dlo_test:1:12900",
          quick_pay: { name: "Delivery payment", location_id: "loc_test", price_money: { amount: 12900, currency: "USD" } },
        });
        return Response.json({ payment_link: { id: "link_test", url: "https://square.link/u/test", order_id: "order_test" } });
      }) as typeof fetch,
    };
    await expect(squareActionHandlers.create_payment_link({
      idempotency_key: "dlo_test:1:12900", location_id: "loc_test", name: "Delivery payment", amount_cents: 12900, currency: "USD",
    }, context)).resolves.toEqual({ id: "link_test", url: "https://square.link/u/test", order_id: "order_test" });
  });

  it("rejects invalid money and unsafe redirects before any network request", async () => {
    const context = { apiKey: "test", fetcher: (async () => { throw new Error("network must not be called"); }) as typeof fetch };
    const valid = { idempotency_key: "test", location_id: "test", name: "test", amount_cents: 100, currency: "USD" };
    for (const input of [{ amount_cents: 0 }, { amount_cents: 1.5 }, { amount_cents: 2147483648 }, { currency: "CAD" }, { redirect_url: "javascript:alert(1)" }]) {
      await expect(squareActionHandlers.create_payment_link({ ...valid, ...input }, context)).rejects.toMatchObject({ status: 400 });
    }
  });

  it("reads the persisted Square identifiers and normalizes link responses", async () => {
    const context = { apiKey: "test", fetcher: (async (url: RequestInfo | URL) => {
      if (String(url).includes("/payment-links/")) return Response.json({ payment_link: { id: "link", url: "https://square.link/u/test", order_id: "order" } });
      expect(String(url)).toMatch(/\/v2\/payments\/payment%2Fid$/);
      return Response.json({ payment: { id: "payment/id", status: "COMPLETED" } });
    }) as typeof fetch };
    await expect(squareActionHandlers.retrieve_payment_link({ id: "link" }, context)).resolves.toMatchObject({ id: "link", order_id: "order" });
    await expect(squareActionHandlers.get_payment({ payment_id: "payment/id" }, context)).resolves.toEqual({ payment: { id: "payment/id", status: "COMPLETED" } });
  });

  it("preserves personal-token validation and validates OAuth through the same locations endpoint", async () => {
    const fetcher = (async () => Response.json({ locations: [{ id: "loc", name: "Store", merchant_id: "merchant" }] })) as typeof fetch;
    await expect(validateSquareCredential("personal", fetcher)).resolves.toMatchObject({ profile: { accountId: "merchant" } });
    const result = await credentialValidators.oauth2!({
      authType: "oauth2", accessToken: "oauth", tokenType: "Bearer",
      profile: { accountId: "oauth2", displayName: "Square", grantedScopes: [] }, metadata: { scope: "ORDERS_READ PAYMENTS_READ" },
    }, { fetcher });
    expect(result).toMatchObject({ profile: { accountId: "merchant" }, grantedScopes: ["ORDERS_READ", "PAYMENTS_READ"] });
    expect(provider.authTypes).toEqual(["api_key", "oauth2"]);
    for (const forbidden of ["create_payment", "refund", "refund_payment", "complete_payment", "cancel_payment"]) {
      expect(provider.actions.some(a => a.name === forbidden)).toBe(false);
    }
  });

  it("does not propagate provider PII in errors", async () => {
    const context = { apiKey: "test", fetcher: (async () => Response.json({ errors: [{ detail: "private buyer@example.test" }] }, { status: 400 })) as typeof fetch };
    await expect(squareActionHandlers.get_payment({ payment_id: "test" }, context)).rejects.toThrow("Square request failed with 400");
  });
});
