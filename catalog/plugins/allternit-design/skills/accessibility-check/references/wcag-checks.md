# WCAG 2.2 AA checks you can run from code or screenshots

Use with the accessibility-check skill. "Code" means source or the live DOM. "Shot" means a screenshot. "Human" means it cannot be confirmed without a screen reader or a real user. Passing every row here does not mean the product conforms to WCAG.

## Perceivable

| Criterion | How to test | Evidence | Needs a human |
| --- | --- | --- | --- |
| 1.1.1 Non-text content | Every img has alt, or alt="" if decorative; icon-only buttons have an accessible name. | Code | Whether the alt text is useful. |
| 1.2.x Captions, audio description | Check that video and audio have captions or a transcript. | Code | Whether captions are accurate and in sync. |
| 1.3.1 Info and relationships | Headings are real h1-h6 in order; lists are lists; tables have th; form fields are grouped with fieldset/legend where needed. | Code | How it sounds with a screen reader. |
| 1.3.2 Meaningful sequence | Read the DOM order; it should match the visual order. | Code | Rare cases with CSS reordering. |
| 1.3.4 Orientation | No CSS or manifest lock to one orientation. | Code | None. |
| 1.3.5 Identify input purpose | Personal fields carry autocomplete values (name, email, tel, street-address). | Code | None. |
| 1.4.1 Use of color | Errors, links in text and chart series have a second cue: icon, underline, label, pattern. | Shot | None. |
| 1.4.3 Contrast (minimum) | Compute ratio: 4.5:1 text, 3:1 large text. Include placeholder, disabled-but-informative and text over images. | Code or shot | Text over varying images. |
| 1.4.4 Resize text | Zoom the browser to 200 percent; nothing is cut off or overlaps. | Live page | None. |
| 1.4.5 Images of text | Text is real text, except logos. | Code | None. |
| 1.4.10 Reflow | At 320 CSS px width there is no horizontal scroll, except maps, data tables, and similar. | Live page | None. |
| 1.4.11 Non-text contrast | Input borders, icons that carry meaning, focus rings and chart marks reach 3:1 against their background. | Code or shot | None. |
| 1.4.12 Text spacing | Apply line-height 1.5, paragraph spacing 2x, letter spacing 0.12em, word spacing 0.16em with a test style; nothing is lost. | Live page | None. |
| 1.4.13 Content on hover or focus | Tooltips and popovers can be dismissed with Escape, hovered over, and stay until dismissed. | Code or live page | None. |

## Operable

| Criterion | How to test | Evidence | Needs a human |
| --- | --- | --- | --- |
| 2.1.1 Keyboard | Every action works with Tab, Enter, Space, arrows, Escape. Look for click handlers on div/span with no role, tabindex and key handler. | Code or live page | Custom widgets with many keys. |
| 2.1.2 No keyboard trap | Tab into and out of modals, menus and embedded widgets. | Live page | None. |
| 2.1.4 Character key shortcuts | Single-key shortcuts can be turned off, remapped, or only fire on focus. | Code | None. |
| 2.2.1 Timing adjustable | Session timeouts and auto-advance can be extended or stopped. | Code | None. |
| 2.2.2 Pause, stop, hide | Anything moving or updating for more than 5 seconds has a control. | Code or live page | None. |
| 2.3.1 Three flashes | No content flashes more than 3 times in a second. | Code | A video review if there is footage. |
| 2.4.1 Bypass blocks | A skip link or landmarks exist. | Code | None. |
| 2.4.2 Page titled | Each page or route has a distinct title. | Code | None. |
| 2.4.3 Focus order | Tab order follows reading order; modals move focus in and return it on close. | Live page | None. |
| 2.4.4 Link purpose | Link text makes sense alone; no bare "click here". | Code | None. |
| 2.4.6 Headings and labels | Headings and labels describe their content. | Code | Whether they are clear. |
| 2.4.7 Focus visible | A visible focus style exists on every control; no outline: none without a replacement. | Code or live page | None. |
| 2.4.11 Focus not obscured (min) | Focused item is not fully hidden by sticky headers, cookie bars or chat widgets. Tab through with those on. | Live page | None. |
| 2.5.3 Label in name | The accessible name contains the visible label text. | Code | None. |
| 2.5.7 Dragging movements | Every drag has a click or tap alternative (buttons to move items, a type-in field for sliders). | Code | None. |
| 2.5.8 Target size (min) | Targets at least 24 by 24 CSS px, or spaced so a 24px circle around each does not overlap another. Inline text links are exempt. | Code or shot | None. |

## Understandable

| Criterion | How to test | Evidence | Needs a human |
| --- | --- | --- | --- |
| 3.1.1 Language of page | html lang is set and correct. | Code | None. |
| 3.1.2 Language of parts | Passages in another language carry lang. | Code | None. |
| 3.2.1 / 3.2.2 On focus, on input | Focusing a field or changing a value does not move focus or submit by itself. | Code or live page | None. |
| 3.2.3 / 3.2.4 Consistent navigation and identification | Nav order and the names of repeated controls match across pages. | Shot | None. |
| 3.2.6 Consistent help | A help link or contact sits in the same place across pages. | Shot | None. |
| 3.3.1 Error identification | Errors are in text, name the field, and are linked with aria-describedby or similar. | Code | How errors are announced. |
| 3.3.2 Labels or instructions | Each input has a visible label, not only a placeholder. | Code | None. |
| 3.3.3 Error suggestion | The message says how to fix it. | Code | Whether the wording is clear. |
| 3.3.4 Error prevention | Legal, financial or data-deleting submits can be reviewed, corrected or undone. | Code | None. |
| 3.3.7 Redundant entry | Info already given in the same flow is not asked for again, or is pre-filled. | Live page | None. |
| 3.3.8 Accessible authentication (min) | Login does not need a memory test, puzzle or transcription; paste is allowed in password and code fields; password managers work. | Code | None. |

## Robust

| Criterion | How to test | Evidence | Needs a human |
| --- | --- | --- | --- |
| 4.1.2 Name, role, value | Custom controls expose role, name and state (aria-expanded, aria-checked, aria-selected) that update. Prefer native elements. | Code | Real announcements in a screen reader. |
| 4.1.3 Status messages | Toasts, cart counts and form results use role=status, role=alert or aria-live. | Code | Whether they are announced, and not too often. |

## What only people can confirm

- A screen reader pass on the main task with at least one of VoiceOver, TalkBack, NVDA. Focus order, announcements, and live regions often look right in code and sound wrong.
- Plain-language and cognitive load: whether steps, labels and errors make sense to a first-time user.
- Caption and transcript accuracy, and audio description quality.
- Voice control and switch access on a real device.
- Testing with disabled users. Note who tested, what device and which assistive tool, and report that as the evidence.

## How to report

List each row you tested as pass, fail or not tested, with the evidence type. Failures get a number, the place in code or screen, the measured value and a fix. Never write "WCAG compliant" or "passes AA". Write "no failures found in the checks listed, on the evidence examined".
