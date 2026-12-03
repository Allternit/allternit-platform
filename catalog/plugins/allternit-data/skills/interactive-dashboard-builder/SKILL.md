---
name: interactive-dashboard-builder
description: "Build a self-contained interactive HTML dashboard with KPI cards, charts, filters and a sortable table that opens in any browser with no server. Use when the user asks for a dashboard, an interactive report, or a shareable HTML file with charts and filters."
---

# Interactive dashboard builder

Produce one HTML file with the data embedded, a few KPI cards, two or three charts, one or two filters and a table. It should open by double-click and say clearly what it shows and when the data is from.

## Inputs

Required:
- The data or the query that produces it (file, pasted rows, or a connected warehouse).
- The questions the dashboard should answer, or the audience.

Helpful, ask once and move on if they have none:
- The 3 to 5 numbers that matter most.
- Filters they expect (date range, region, product, segment).
- Brand colors, and whether it will be shared outside the team.

If the data is a warehouse table, plan to query aggregates and embed the results, not the raw rows.

## Steps

1. **Define the layout.** KPI row first, then at most 2 or 3 charts, then a detail table. Each element answers a named question.
2. **Pull and aggregate the data.** Run read-only queries. Pre-aggregate so the embedded data stays small (see sizes below). Record each query and the as-of date.
3. **Build from the template** below: replace `DATA`, titles, chart types and filter fields. Choose chart types with the data-visualization skill.
4. **Wire the filters.** One function reads the filter values, computes the filtered rows, then updates KPIs, charts and the table together.
5. **Check it.** Open the file or read it back: totals match your queries, filters change every element, empty filter results show a message, numbers are formatted, and it works at phone width.
6. **Deliver** the file path, a list of the queries used, and the as-of date shown in the header.

## Data size

| Rows embedded | Approach |
|---|---|
| Under 1,000 | Embed raw rows. Full interactivity. |
| 1,000 to 10,000 | Embed; pre-aggregate for charts. |
| 10,000 to 100,000 | Pre-aggregate in the query, embed only the summary. |
| Over 100,000 | Not for a client-side file. Recommend a BI tool or a paginated app. |

Keep line charts under 500 points per series, bar charts under 50 categories, scatter plots under 1,000 points, and tables under 200 visible rows (paginate beyond that). For many charts set `animation: false`, and use `chart.update("none")` on filter changes.

## Template

```html
<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Dashboard title</title>
<script src="https://cdn.jsdelivr.net/npm/chart.js@4.5.1" integrity="sha384-jb8JQMbMoBUzgWatfe6COACi2ljcDdZQ2OxczGA3bGNeWe+6DChMTBJemed7ZnvJ" crossorigin="anonymous"></script>
<style>
  :root { --bg:#f7f7f8; --card:#fff; --text:#1c1c1e; --muted:#6b6b70; --accent:#4C72B0; --accent2:#DD8452; --line:#e3e3e6; }
  * { box-sizing: border-box; }
  body { margin:0; font:14px/1.45 system-ui, sans-serif; background:var(--bg); color:var(--text); }
  main { max-width:1200px; margin:0 auto; padding:20px; }
  header { display:flex; flex-wrap:wrap; gap:12px; justify-content:space-between; align-items:end; margin-bottom:16px; }
  h1 { font-size:20px; margin:0; } .sub { color:var(--muted); font-size:12px; }
  select { padding:6px 8px; border:1px solid var(--line); border-radius:6px; background:var(--card); }
  .kpis { display:grid; grid-template-columns:repeat(auto-fit,minmax(180px,1fr)); gap:12px; margin-bottom:16px; }
  .card { background:var(--card); border:1px solid var(--line); border-radius:8px; padding:14px; }
  .kpi .label { color:var(--muted); font-size:12px; } .kpi .value { font-size:26px; font-weight:600; }
  .charts { display:grid; grid-template-columns:repeat(auto-fit,minmax(340px,1fr)); gap:12px; margin-bottom:16px; }
  .chart-box { position:relative; height:280px; }
  table { width:100%; border-collapse:collapse; } th, td { padding:8px; border-bottom:1px solid var(--line); text-align:left; }
  th { cursor:pointer; color:var(--muted); font-weight:600; }
  .empty { color:var(--muted); padding:24px; text-align:center; }
</style>
</head>
<body><main>
<header>
  <div><h1>Dashboard title</h1><div class="sub" id="asof"></div></div>
  <label>Region <select id="region"></select></label>
</header>
<section class="kpis" id="kpis"></section>
<section class="charts">
  <div class="card"><h2 class="sub">Revenue by month</h2><div class="chart-box"><canvas id="c1"></canvas></div></div>
  <div class="card"><h2 class="sub">Revenue by product</h2><div class="chart-box"><canvas id="c2"></canvas></div></div>
</section>
<section class="card"><table id="tbl"><thead></thead><tbody></tbody></table><div class="empty" id="empty" hidden>No rows match these filters.</div></section>
<script>
// Replace with real, pre-aggregated rows from the queries you ran.
const ASOF = "YYYY-MM-DD";
const DATA = [ { month:"2025-01", region:"North", product:"A", revenue:1200, orders:30 } /* ... */ ];
const fmt = n => n >= 1e6 ? (n/1e6).toFixed(1)+"M" : n >= 1e3 ? (n/1e3).toFixed(1)+"K" : String(Math.round(n));
const sum = (rows, k) => rows.reduce((a, r) => a + r[k], 0);
const groupSum = (rows, key, val) => { const m = {}; rows.forEach(r => m[r[key]] = (m[r[key]]||0) + r[val]); return m; };
const sel = document.getElementById("region");
["All", ...new Set(DATA.map(r => r.region))].forEach(v => sel.add(new Option(v, v)));
document.getElementById("asof").textContent = "Data as of " + ASOF;
const opts = { animation:false, responsive:true, maintainAspectRatio:false, plugins:{ legend:{ display:false } }, scales:{ y:{ beginAtZero:true } } };
const c1 = new Chart(document.getElementById("c1"), { type:"line", data:{ labels:[], datasets:[{ data:[], borderColor:"#4C72B0", tension:.2 }] }, options:opts });
const c2 = new Chart(document.getElementById("c2"), { type:"bar", data:{ labels:[], datasets:[{ data:[], backgroundColor:"#4C72B0" }] }, options:opts });
let sortKey = "month", sortDir = 1;
function render() {
  const rows = DATA.filter(r => sel.value === "All" || r.region === sel.value);
  const kpis = [["Revenue", fmt(sum(rows,"revenue"))], ["Orders", fmt(sum(rows,"orders"))],
                ["Avg order value", rows.length ? fmt(sum(rows,"revenue")/Math.max(sum(rows,"orders"),1)) : "n/a"]];
  const k = document.getElementById("kpis"); k.replaceChildren();
  kpis.forEach(([l, v]) => { const d = document.createElement("div"); d.className = "card kpi";
    d.innerHTML = '<div class="label"></div><div class="value"></div>';
    d.children[0].textContent = l; d.children[1].textContent = v; k.append(d); });
  const m = groupSum(rows, "month", "revenue"), p = groupSum(rows, "product", "revenue");
  c1.data.labels = Object.keys(m).sort(); c1.data.datasets[0].data = c1.data.labels.map(x => m[x]); c1.update("none");
  c2.data.labels = Object.keys(p); c2.data.datasets[0].data = Object.values(p); c2.update("none");
  const cols = ["month","region","product","revenue","orders"];
  const thead = document.querySelector("#tbl thead"), tbody = document.querySelector("#tbl tbody");
  thead.replaceChildren(); tbody.replaceChildren();
  const hr = thead.insertRow(); cols.forEach(c => { const th = document.createElement("th"); th.textContent = c;
    th.onclick = () => { sortDir = sortKey === c ? -sortDir : 1; sortKey = c; render(); }; hr.append(th); });
  [...rows].sort((a,b) => (a[sortKey] > b[sortKey] ? 1 : -1) * sortDir).slice(0, 200)
    .forEach(r => { const tr = tbody.insertRow(); cols.forEach(c => tr.insertCell().textContent = r[c]); });
  document.getElementById("empty").hidden = rows.length > 0;
}
sel.onchange = render; render();
</script>
</main></body></html>
```

To extend it: add a date-range filter with two `<input type="date">` fields and one more condition in the filter, add a doughnut chart with `type: "doughnut"` for a share of a few categories, and add a second `<select>` for another dimension. Keep one `render()` that recomputes everything.

## Output format

```
File: [path to the HTML]
What it shows: [KPIs, charts, filters, one line each]
Data: [source, period, as-of date, rows embedded]
Queries: [each query used, with the aggregation grain]
Checks: [totals compared with the queries; filters tested]
Limits: [anything not covered, sampling, definitions assumed]
```

## Rules

- Never invent data. The sample row in the template is a placeholder and must be replaced with real results. If you cannot get the data, say so rather than filling it in.
- State the assumptions (definitions, filters, timezone) in the file footer and the queries in your reply.
- Flag small samples, and do not present a correlation in the charts as a cause.
- Only run read-only queries. Never run write or DDL statements against a database without asking.
- Ask before running expensive queries on a production warehouse, and aggregate in the database instead of pulling raw rows.
- Do not embed credentials, API keys or personal data the viewer should not see. Ask before including names, emails or IDs, since the file may be forwarded.
- Write text into the page with `textContent`, not `innerHTML`, when it comes from data.
- The file loads Chart.js from a CDN. If the user needs it fully offline, say so and inline the library.
- Do not share or upload the file anywhere. Hand it to the user.
