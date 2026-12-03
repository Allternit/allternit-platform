---
name: staff-schedule
description: "Draft a week's shift plan from staff availability, contracted hours and coverage needs, flagging overtime and gaps. Use when the owner says make the rota, plan next week's shifts, who works when, or can I cover opening hours with this team."
---

# Staff schedule

Build a one-week shift plan that covers the business's opening hours with the people available. It is a draft. The owner confirms it with staff and checks local labour rules before it is shared.

## Inputs

Required:
- Opening hours for each day of the week, and the number of people needed at each time (for example two at the till from 11:00 to 14:00).
- Each person: name, availability by day, hours they are contracted or want per week, maximum hours, and any days off already agreed.
- The week start date, written out in full.

Ask once if missing:
- Skills or roles that must be covered (opening, closing, a licensed stylist, a driver).
- Break rules the owner follows.
- Whether the owner works shifts too, and their limits.
- Overtime threshold the owner uses. If they do not know it, ask them to check local rules, and do not assume one.

## Steps

1. **Restate the need** as a grid of day, time block and people required. Confirm it back in short form.
2. **Restate availability** as a grid per person. Mark conflicts with agreed days off.
3. **Fill fixed cover first:** opening, closing and any role only one person can do.
4. **Fill the rest** to spread hours fairly, respect each person's preferred and maximum hours, and avoid very short gaps between shifts (for example closing then opening the next morning). Say when you made a trade-off.
5. **Total each person's hours** for the week and compare with their contract and the overtime threshold. Show the sum.
6. **Flag problems:** uncovered blocks, anyone over their maximum or the overtime threshold, split shifts, shifts without a break, long runs of days without a day off.
7. **Offer a fix** for each flag as an option: ask a named person to extend, change opening hours, the owner covers a block. Do not change anything yourself.

## Output format

```
Need: day and time block grid
Schedule: table with people as rows and days as columns, shift times in each cell
Hours: per person, total vs contract vs maximum
Flags: uncovered blocks and overtime, each with options
Check locally: rules the owner must confirm
```

## Quality checks

- Every shift lies inside the person's stated availability.
- Every block in the need grid is covered or flagged as a gap.
- Hours totals add up. Re-add them.
- No person is shown working a day marked as an agreed day off.
- Names are spelled as given.

## Not in scope

- Sending the schedule, texting staff or booking anyone. The owner shares it.
- Labour law. Minimum rest, break entitlements, overtime rates, rules for young workers and notice periods for schedule changes differ by place. Tell the owner to check them with the local labour authority or their adviser, and list the points in "Check locally".
- Pay calculation, payroll or tax.

## When it cannot be covered

If the team cannot cover the hours, say so plainly with the number of hours short. Give the owner the choices (shorter hours, another person, owner cover) and let them decide.

## Worked example

See [references/example.md](references/example.md) for a filled example (fictional Northwind Bakery).

## Local labour rules checks

Each point below depends on where the business is. Mark each one "check local labour rules" in the output, and do not state what the law says.
- **Tipped shifts:** note which shifts are tipped, since minimum wage rules and tip sharing rules can differ for tipped staff. Show tipped hours separately in the hours table.
- **Split shifts:** flag any day where a person has a gap of more than the owner's set break between two parts. Some places require extra pay or notice. Say "check local labour rules".
- **Minimum rest between shifts:** compute the hours between the end of one shift and the start of the next for each person, and list any gap under the owner's chosen minimum (ask the owner for it; if they do not know, say "check local labour rules" and use 11 hours as a prompt only).
- **Young workers and notice for schedule changes:** ask whether any staff are under 18 and whether the owner must give advance notice of schedules.

## Trade variants

- **Salon:** schedule by appointment load, with a stylist on each service type; allow cleaning and prep time between clients.
- **Trades / contractor:** schedule by job and travel, not opening hours; show two-person jobs and the vehicle each team has.
- **Retail shop:** cover by hour of the day: opening, lunch peak, closing and delivery receiving; flag a single person alone.
- **Food service:** cover prep, service and close separately; flag long service shifts without a break and late close followed by an early open.
