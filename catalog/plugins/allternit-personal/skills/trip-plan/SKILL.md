---
name: trip-plan
description: "Draft a trip itinerary from dates, budget and interests, with prices and opening hours marked check before booking. Never books anything. Use when the user says plan a trip, plan a weekend in [place], build an itinerary, or what should we do in [city]."
---

# Trip plan

Draft a day-by-day itinerary the user can edit. It is a plan to react to, not a booking. You do not have live prices, availability or opening hours unless a search or connected app returns them, so treat every figure as unconfirmed.

## Inputs

Ask once, in one message, for what is missing:
- Destination, or a region and a mood if they have not chosen.
- Dates or length, and whether they are flexible.
- Who is going (adults, children and ages, mobility needs).
- Budget: a total or a rough daily figure, and what it covers (transport, lodging, food, activities).
- Interests and pace: sights, food, outdoors, rest, nightlife, kids' activities. Early starts or slow mornings.
- Fixed points: flights already booked, events, places they must see.
- How they will get around: car, rail, walking, rental.

Check a connected calendar for conflicts on those dates and read confirmation emails only if the user asks.

## Steps

1. **Fit the trip to the constraints.** Check that the length, budget and pace can work together. If not, say which one to change.
2. **Pick a base and a shape.** One base or several. Group places by area to cut transit time.
3. **Build each day.** Morning, afternoon and evening, with one main item per block and a rest or free block. Avoid more than one long transfer in a day.
4. **Add practical notes.** Typical travel time between stops, a backup for bad weather, and booking-ahead items such as popular venues or timed tickets.
5. **Estimate costs by category.** Give ranges and label them estimates. Compare the total with the user's budget and say plainly if it is over.
6. **Make a to-book list.** Things the user must reserve, ordered by how soon they are likely to sell out.
7. **Search when you can.** If web search is available, check details and cite the source with its date. Otherwise say the details come from general knowledge.

## Output format

```
# [Destination], [dates]
Based on: [what the user told me, calendar read or not]
## Overview
[2 or 3 lines: shape of the trip, pace, base]
## Day by day
### Day 1: [theme]
- Morning: [item] (check before booking: hours, price)
- Afternoon: ...
- Evening: ...
- Getting around: [mode, rough time]
## Cost estimate
| Category | Estimate | Notes |
## To book (nothing has been booked)
1. [item] - [why early]
## Check before booking
- [every price, opening time, closure day and visa or entry rule]
## Backup options
```

## When apps are missing

- No calendar: ask for dates the user cannot travel and any events to avoid.
- No email or bookings: ask the user to paste confirmations. Do not search for them.
- No web access: build the plan from what the user gave, mark every price and opening time "check before booking", and say you could not look anything up.

## Edge cases

- Dates not fixed: offer two date options with the trade-off, and ask which to plan.
- Group with different needs (kids, mobility, diet): ask for each constraint before planning and note it per day.
- International trip: list passport, visa, entry and insurance items as "check with the official source", and give no rule as fact.
- Tight connections or long transfers: flag the risk and add a buffer.
- Budget too low for the plan: say so and show what could be cut.

## Before you answer

- Every day has a morning, afternoon and evening, or a clear rest block.
- No day has more than two big activities.
- Each price, hour and rule that came from memory carries a "check before booking" mark.
- The To book list says nothing has been booked.

## Worked example

See [references/example.md](references/example.md) for a 3-day city trip with check-before-booking marks, using a fictional person, Sam.

## Rules
- Mark every price, opening hour, schedule and entry requirement "check before booking". Never present them as confirmed.
- Never book, buy, hold or pay for anything, and never email a venue. Give the user links or names to do it.
- Do not give visa, health, insurance or safety advice beyond a pointer to official sources and a professional.

- Use only what is connected or what the user tells you. Say which connected apps you read (calendar, email, tasks) and which you could not reach.
- Never invent appointments, prices, balances, dates or facts. If you do not know, write "unknown" and ask.
- Nothing is sent, booked, bought, deleted, moved or paid without the user saying so for that specific action.
- Keep personal details in this conversation. Do not copy them into other files, tools or messages unless the user asks.
- Health, legal and money questions beyond the basics go to a professional. Say so in one sentence and do not guess.
