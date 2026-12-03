---
name: accessibility-check
description: "Check a screen, page or component against the WCAG 2.2 AA checks that can actually be done: contrast with computed ratios, focus order, labels, target size and motion. Use when the user says accessibility check, a11y review, is this accessible, check contrast, or WCAG."
---

# Accessibility check

Run the WCAG 2.2 AA checks that can be done from what you have, with numbers where numbers exist, and say plainly what was not checked. This is a check, not a certification.

## Inputs

Required:
- The thing to check: a URL, a file or component in the repo, a screenshot, or a design file.

Helpful, ask once:
- Target level (default WCAG 2.2 AA) and any legal or contract requirement.
- Light and dark themes, if both exist.
- Whether you may open the page and run code (to read computed colors and the accessibility tree).

If you can run code or open the page, read real computed styles and the focus order. If you only have a screenshot, say that color values are sampled from pixels and may be approximate.

## Steps

1. **State the evidence.** One line: live page, source code, screenshot, or description. Each check below says which kind of evidence it used.
2. **Contrast.** For each text and key UI pair, get the foreground and background colors and compute the ratio with the WCAG formula (relative luminance). Show the two colors and the ratio. Thresholds: 4.5:1 normal text, 3:1 large text (18pt, or 14pt bold) and for UI component edges, icons and focus indicators. Check hover, disabled-but-informative, placeholder and text over images separately.
3. **Keyboard and focus order.** Tab through the page or read the markup. Is the order logical? Is focus visible (2.4.7, 2.4.11 focus not obscured)? Any keyboard trap, any control reachable only by mouse, any custom widget without key support?
4. **Names, labels and structure.** Every input has a visible label that is programmatically linked; buttons and links have meaningful names; images have useful alt text or are marked decorative; headings are in order; landmarks exist; errors are tied to their fields.
5. **Target size.** Pointer targets at least 24 by 24 CSS pixels, or spaced so a 24px circle fits (2.5.8). Note anything smaller. Many phone designs aim higher (44 to 48), mention it as advice, not a failure.
6. **Motion and timing.** Animation that auto-plays over 5 seconds can be paused; nothing flashes more than 3 times a second; `prefers-reduced-motion` is respected; time limits can be extended.
7. **Other quick checks.** Page language set, zoom to 200 percent and reflow at 320px width without two-way scroll, color is not the only signal, text can be resized, drag actions have a non-drag alternative (2.5.7).
8. **Write the fix** for every failure, using the product's tokens (for example "raise text color from #8A8A8A to #6B6B6B, ratio 5.3:1").

## Contrast method

- Convert each sRGB channel to linear: c/12.92 if c <= 0.03928, else ((c+0.055)/1.055)^2.4, with c in 0 to 1.
- Relative luminance L = 0.2126 R + 0.7152 G + 0.0722 B.
- Ratio = (L lighter + 0.05) / (L darker + 0.05). Round down to one decimal; 4.49 does not pass as 4.5.
- For text on gradients or images, measure the worst spot and say so.
- Run the numbers with code when you can, not by eye.

## Output format

```
# Accessibility check: [target]
Evidence: [what you examined]  Standard: WCAG 2.2 AA
## Failures (table: # / criterion / where / measured / fix)
## Passes with numbers (contrast table: pair / colors / ratio / result)
## Needs a human (screen reader testing, cognitive review, captions quality)
## Not checked (list every area skipped and why)
```

## Worked example (fictional: Northwind Bakery ordering app)

```
Evidence: source of CheckoutForm.tsx and theme.css, no live page  Standard: WCAG 2.2 AA
## Failures
| # | criterion | where | measured | fix |
| 1 | 1.4.3 Contrast (Minimum) | Placeholder in "Pickup name" | #9A9A9A on #FFFFFF = 2.8:1 | Change to #6B6B6B (5.3:1) |
| 2 | 3.3.2 Labels or Instructions | "Phone" input | placeholder only, no label | Add a visible label linked with for/id |
## Passes with numbers
| pair | colors | ratio | result |
| Button text | #FFFFFF on #8A4B1F | 6.4:1 | pass (4.5:1) |
## Needs a human
Screen reader read-through of the order summary and the pickup-slot picker.
## Not checked
Zoom to 200 percent and dark theme: no running page.
```

Criterion-by-criterion method is in [references/wcag-checks.md](references/wcag-checks.md).

## Rules

- Never say the product is "compliant", "accessible" or "passes WCAG". Say which checks passed on what you examined.
- Show the computed ratio, not a guess. If you cannot compute it, say "not measured".
- A tool or checklist cannot replace testing with assistive technology and real users. Say so once, briefly.
- Keep the existing brand and design system; fix within it, and when a brand color fails, offer the nearest passing shade.
- Do not edit code or push anything unless the user says so.
