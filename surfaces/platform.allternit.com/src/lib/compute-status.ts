import { api } from "@/lib/api-client";

interface ComputeStatusBody {
  state?: "none" | "paired" | "provisioning" | "hosted" | "suspended";
  gate?: boolean;
}

let cached: Promise<boolean> | null = null;

/**
 * Whether the signed-in account can reach a computer. Node-only reads
 * (org credits ledger, announcements) are relayed to that computer, so for an
 * account without one the console skips them instead of firing a request the
 * compute gate will refuse. Fails open: any error means "try the call".
 * One cached answer per page load.
 */
export function hasComputer(): Promise<boolean> {
  if (!cached) {
    cached = api
      .get<ComputeStatusBody>("/api/v1/account/compute-status")
      .then((s) => !(s.gate === true && (s.state === "none" || s.state === "suspended")))
      .catch(() => true);
  }
  return cached;
}
