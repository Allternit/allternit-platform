import { createContext, useCallback, useContext } from "react";
import { useAuth } from "@clerk/clerk-react";

// Every admin call goes to cloud-api /api/v1/admin/* with the Clerk session token.
// cloud-api's require_admin (ALLTERNIT_ADMIN_USER_IDS) is the real lock; a 403 here
// flips the whole app to the "Admins only" screen.

export function apiBase() {
  return String(import.meta.env.VITE_ALLTERNIT_CLOUD_API_URL || "https://api.allternit.com").replace(/\/$/, "");
}

export class ApiError extends Error {
  constructor(message: string, public status: number) {
    super(message);
    this.name = "ApiError";
  }
}

/** Set by the app shell; any 403 from an admin route calls it. */
export const ForbiddenContext = createContext<(forbidden: boolean) => void>(() => {});

async function readError(response: Response): Promise<string> {
  const text = await response.text().catch(() => "");
  try {
    const body = JSON.parse(text);
    const nested = typeof body.error === "object" && body.error ? body.error.message : undefined;
    return String(body.reason || body.message || nested || body.error || `Request failed (${response.status})`);
  } catch {
    return text.trim() || `Request failed (${response.status})`;
  }
}

export function useApi() {
  const { getToken } = useAuth();
  const setForbidden = useContext(ForbiddenContext);

  return useCallback(
    async <T,>(path: string, init?: { method?: string; body?: unknown }): Promise<T> => {
      const send = async (skipCache: boolean) => {
        const token = await getToken(skipCache ? { skipCache: true } : undefined);
        if (!token) throw new ApiError("Sign in again to continue.", 401);
        return fetch(`${apiBase()}${path}`, {
          method: init?.method ?? "GET",
          headers: {
            Authorization: `Bearer ${token}`,
            ...(init?.body !== undefined ? { "Content-Type": "application/json" } : {}),
          },
          body: init?.body !== undefined ? JSON.stringify(init.body) : undefined,
        });
      };
      let response = await send(false);
      // Clerk tokens live 60 s; a background tab can hold an expired one. Ask once for a fresh token.
      if (response.status === 401) response = await send(true);
      if (response.status === 403) {
        setForbidden(true);
        throw new ApiError("This page is for Allternit admins.", 403);
      }
      if (!response.ok) throw new ApiError(await readError(response), response.status);
      if (response.status === 204) return undefined as T;
      return (await response.json().catch(() => ({}))) as T;
    },
    [getToken, setForbidden],
  );
}

export function errorText(err: unknown, fallback: string) {
  if (err instanceof Error) {
    if (err.name === "AbortError") return "Request timed out. The cloud API did not respond.";
    if (err instanceof TypeError) return "Could not reach the cloud API.";
    return err.message || fallback;
  }
  return fallback;
}
