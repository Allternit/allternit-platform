// GET /api/v1/admin/customers (CONTRACT.md §7). The activity fields are optional so the page
// still works against a cloud-api that has not shipped them yet.

export interface OpenResearch {
  enabled: boolean;
  contract_ref?: string | null;
  set_at?: string | null;
}

export interface CustomerRow {
  userId: string;
  email: string | null;
  name: string | null;
  signedUpAt: string | null;
  planId: string | null;
  planStatus: string | null;
  billingProvider?: string | null;
  stripeCustomerId: string | null;
  computerStatus: string | null;
  emailsSent: string[];
  open_research?: OpenResearch | null;
  lastActiveAt?: string | null;
  lastSurface?: string | null;
  segments?: string[];
  topEvents?: Array<{ event: string; count: number }>;
  /** Newsletter opt-in (CONTRACT.md §10). Absent until cloud-api adds it to this route. */
  newsletter?: boolean | null;
  newsletterOptedInAt?: string | null;
}

export interface CustomersResponse {
  totalSignups: number;
  paying: number;
  customers: CustomerRow[];
}

export function isPaying(row: CustomerRow) {
  return row.planStatus === "active" || row.planStatus === "trialing" || row.planStatus === "past_due";
}

export function billedByLabel(row: CustomerRow) {
  if (!row.planId) return "—";
  if (row.billingProvider === "apple") return "Apple";
  if (row.billingProvider === "google") return "Google";
  return "Stripe";
}

export function planLabel(row: CustomerRow) {
  if (!row.planId) return "Free";
  const name = row.planId.charAt(0).toUpperCase() + row.planId.slice(1);
  return row.planStatus && row.planStatus !== "active" ? `${name} (${row.planStatus.replace("_", " ")})` : name;
}

export function usesMost(row: CustomerRow) {
  const top = row.topEvents ?? [];
  if (!top.length) return "none yet";
  return top
    .slice(0, 2)
    .map((e) => `${e.event} ×${e.count}`)
    .join(", ");
}
