---
name: design-system-audit
description: "Audit code or screenshots for inconsistent colors, type sizes, spacing and components, and propose tokens to fix it. Use when the user says design system audit, find inconsistent styles, clean up our CSS, what tokens do we need, or why do our screens look different."
---

# Design system audit

Find where a product's visual values drift, count them, and propose a small set of tokens. The aim is consistency inside the user's own system, not a new look.

## Inputs

Required:
- Where to look: a repo path or CSS and component files, or a set of screenshots, or a design file.

Helpful, ask once:
- Whether a design system, token file or style guide already exists (read it first).
- Which screens or areas matter most.
- Framework and styling approach (CSS variables, Tailwind, CSS-in-JS, native styles).

Check connected apps for the design file or docs page before asking.

## Steps

1. **Say what you will cover** and what you will skip, so the audit has a clear edge.
2. **Read the existing tokens.** Find variables, theme files, config. These are the source of truth; anything that duplicates or bypasses them is a finding.
3. **Inventory values** by searching the code (or reading screenshots). For code, first run the read-only counter in [scripts/count_styles.py](scripts/count_styles.py) (`python3 scripts/count_styles.py <path>`; it prints distinct colors, font sizes, spacing and radii and writes nothing), then check what it cannot see:
   - Colors: every hex, rgb or named color; group near-duplicates (for example #333, #343434, #323232).
   - Type: font families, sizes, weights, line heights.
   - Spacing: margins, paddings, gaps; look for off-scale values (13px, 7px).
   - Radius, shadow, border, z-index and motion durations.
   - Components: several versions of the same thing (three button styles, two modals, different empty states).
4. **Count.** For each group, give the number of distinct values and how often each is used. Counts come from the search; say how you counted.
5. **Find the pattern.** Which values are the real system (used most, on the main screens) and which are strays. Do not call a value wrong just because it is rare; check if it is deliberate.
6. **Propose tokens.** Map the strays to the nearest existing token first. Only propose a new token when several values cluster with no match. Give names that follow the naming already in the repo.
7. **Rank by payoff.** Which fixes remove the most variation for the least change. Mark any change that would be visible to users.

## Output format

```
# Design system audit: [scope]
Evidence: [files or screenshots examined, how counted]
## Summary (3 sentences)
## Inventory (table per group: value / count / where / maps to token)
## Duplicate components (component / variants found / suggested single version)
## Proposed tokens (name / value / replaces)
## Fix order (table: step / effort / visible to users?)
## Not covered
```

## Worked example (fictional: Northwind Bakery ordering app)

```
Evidence: ran scripts/count_styles.py on src/ (84 files), then read theme.css
## Inventory (colors)
| value | count | where | maps to token |
| #8A4B1F | 31 | buttons, links | --brand |
| #8B4C20 | 4 | Cart.tsx | --brand (stray, off by 1) |
| #FAF6F1 | 12 | page background | --surface |
## Proposed tokens
| name | value | replaces |
| --space-3 | 12px | 11px (2), 13px (5), 12px (19) |
## Fix order
| step | effort | visible to users? |
| Replace #8B4C20 with --brand | 10 min | no (1 level off) |
| Fold 11px and 13px gaps into --space-3 | 1 hour | slightly |
```

The counting script is [scripts/count_styles.py](scripts/count_styles.py). Run it read-only with `python3 scripts/count_styles.py <path>` and use its table as the starting inventory, then check dynamic and generated values by hand.

## Rules

- Do not restyle by taste. The proposal uses the product's existing values, and any new value comes from the clusters you found.
- Counts must be real. If you sampled, say how much of the code you read.
- Do not claim a value is unused unless you searched for it, including dynamic and generated class names.
- Do not edit files, open a pull request or push to a design tool unless the user says so; offer a patch as a next step.
- Flag accessibility problems you notice (low contrast tokens) and point to the accessibility-check skill.
