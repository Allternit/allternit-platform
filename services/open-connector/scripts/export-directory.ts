import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { loadProviderSources } from "./provider-source.ts";

// Slim app directory snapshot for the cloud-api connections catalog.
// Run from services/open-connector. `--check` fails if the committed file is stale.

const repoRoot = resolve(process.cwd(), "../..");
const curatedPath = join(repoRoot, "cmd/allternit-api/assets/open-design/connectors.json");
const outputPath = join(repoRoot, "cmd/allternit-cloud-api/src/services/connections_catalog_apps.json");

interface Row {
  id: string;
  name: string;
  category: string;
  blurb: string;
  auth: string;
  interactive?: boolean;
  server_url?: string;
  connector_id?: string;
  runs_on?: "computer";
  preset?: MailPreset;
  setup?: Setup;
}

interface MailPreset {
  imapHost: string;
  imapPort: number;
  imapTls: "ssl" | "starttls";
  smtpHost: string;
  smtpPort: number;
  smtpTls: "ssl" | "starttls";
  allowSelfSignedLocal?: boolean;
}

interface Setup {
  steps: string[];
  links: Array<{ label: string; url: string }>;
}

// Catalog-only entries that connect through another connector (Yahoo, iCloud
// and Proton mail over generic_email). They live in the curated file's
// `catalogExtras`, which the design catalog does not read, so they survive a
// regeneration without showing up as design connectors.
interface CatalogExtra {
  id: string;
  name: string;
  category: string;
  description: string;
  auth: string;
  connector_id: string;
  runs_on?: "computer";
  preset?: MailPreset;
  setup?: Setup;
}

function blurb(text: string | undefined): string {
  const flat = (text ?? "").replace(/\s+/g, " ").trim();
  if (flat.length <= 140) return flat;
  return `${flat.slice(0, 139).trimEnd()}…`;
}

async function build(): Promise<string> {
  const rows = new Map<string, Row>();
  for (const { definition: p } of await loadProviderSources()) {
    rows.set(p.service, {
      id: p.service,
      name: p.displayName,
      category: p.categories[0] ?? "Other",
      blurb: blurb(p.description),
      auth: p.authTypes[0] ?? p.auth[0]?.type ?? "no_auth",
    });
  }
  const curated = JSON.parse(await readFile(curatedPath, "utf8")) as {
    connectors: Array<{ id: string; name: string; category?: string; description?: string; auth?: { provider?: string } }>;
    catalogExtras?: CatalogExtra[];
  };
  for (const c of curated.connectors) {
    rows.set(c.id, {
      id: c.id,
      name: c.name,
      category: c.category ?? rows.get(c.id)?.category ?? "Other",
      blurb: blurb(c.description),
      auth: c.auth?.provider ?? rows.get(c.id)?.auth ?? "no_auth",
    });
  }
  for (const x of curated.catalogExtras ?? []) {
    if (!rows.has(x.connector_id)) throw new Error(`catalogExtras ${x.id}: connector ${x.connector_id} is not in the directory`);
    rows.set(x.id, {
      id: x.id,
      name: x.name,
      category: x.category,
      blurb: blurb(x.description),
      auth: x.auth,
      connector_id: x.connector_id,
      ...(x.runs_on ? { runs_on: x.runs_on } : {}),
      ...(x.preset ? { preset: x.preset } : {}),
      ...(x.setup ? { setup: x.setup } : {}),
    });
  }
  rows.set("allternit-delivery", {id:"allternit-delivery", name:"Delivery crew", category:"Operations", blurb:"Order photos, booking, routes, truck loads and exact customer text review.", auth:"session", interactive:true, server_url:"https://api.allternit.com/mcp/delivery"});
  const apps = [...rows.values()].sort((a, b) => a.name.localeCompare(b.name) || a.id.localeCompare(b.id));
  const doc = {
    version: 1,
    generated_from: "services/open-connector provider definitions + cmd/allternit-api open-design connectors.json (curated wins on id)",
    apps,
  };
  return `${JSON.stringify(doc, null, 2)}\n`;
}

const next = await build();
if (process.argv.includes("--check")) {
  let current = "";
  try {
    current = await readFile(outputPath, "utf8");
  } catch {}
  if (current !== next) {
    console.error("connections_catalog_apps.json is stale: run `npm run export:directory` in services/open-connector.");
    process.exit(1);
  }
  console.log("connections_catalog_apps.json is up to date.");
} else {
  await mkdir(dirname(outputPath), { recursive: true });
  await writeFile(outputPath, next);
  console.log(`Wrote ${JSON.parse(next).apps.length} apps to ${outputPath}`);
}
