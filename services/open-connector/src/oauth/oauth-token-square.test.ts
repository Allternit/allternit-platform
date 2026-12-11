import { afterEach, describe, expect, it, vi } from "vitest";
import { requestAuthorizationCodeToken, requestRefreshToken } from "./oauth-token.ts";

afterEach(() => vi.unstubAllGlobals());

describe("Square OAuth absolute token expiry regression", () => {
  it("retains expires_at so stored Square tokens can refresh before expiry", async () => {
    vi.stubGlobal("fetch", async (_url: string, init: RequestInit) => {
      expect(init.headers).toMatchObject({ "content-type": "application/json" });
      expect(JSON.parse(String(init.body))).toMatchObject({ client_id: "sandbox-app", client_secret: "sandbox-secret" });
      return Response.json({ access_token: "sandbox-access", token_type: "bearer", refresh_token: "sandbox-refresh", expires_at: "2027-01-01T00:00:00Z" });
    });
    const common = { clientId: "sandbox-app", clientSecret: "sandbox-secret", tokenEndpointAuthMethod: "client_secret_post" as const, tokenRequestFormat: "json" as const, tokenUrl: "https://connect.squareupsandbox.com/oauth2/token", createError: (message: string) => new Error(message) };
    const granted = await requestAuthorizationCodeToken({ ...common, code: "sandbox-code", redirectUri: "https://connector.example.test/oauth/callback" });
    expect(granted.expiresAt).toBe("2027-01-01T00:00:00.000Z");
    const refreshed = await requestRefreshToken({ ...common, refreshToken: "sandbox-refresh" });
    expect(refreshed.expiresAt).toBe("2027-01-01T00:00:00.000Z");
    expect(refreshed.refreshToken).toBe("sandbox-refresh");
  });

  it("preserves expires_in precedence for existing providers", async () => {
    vi.stubGlobal("fetch", async () => Response.json({ access_token: "test", expires_in: 3600, expires_at: "2027-01-01T00:00:00Z" }));
    const before = Date.now();
    const token = await requestRefreshToken({ clientId: "test", clientSecret: "test", tokenEndpointAuthMethod: "client_secret_post", tokenUrl: "https://provider.example.test/token", refreshToken: "test", createError: message => new Error(message) });
    expect(Date.parse(token.expiresAt!)).toBeGreaterThanOrEqual(before + 3600_000);
    expect(Date.parse(token.expiresAt!)).toBeLessThanOrEqual(Date.now() + 3600_000);
  });
});
