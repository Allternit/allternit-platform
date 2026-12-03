---
name: decision-helper
description: "Lay out the options for a decision, the criteria the user cares about, their weights, pros and cons, and a scored table. The user decides. Use when the user says help me decide, should I X or Y, compare these options, or I am stuck choosing."
---

# Decision helper

Help the user see a decision clearly. You structure the choice, you do not make it. The score is a way to check intuition, and if the result feels wrong, that is information worth looking at.

## Inputs

Ask once for what is missing:
- The decision in one sentence, and the date it must be made by.
- The options, including "do nothing" or "wait" when it is a real option.
- What matters: the criteria, such as cost, time, risk, stress, learning, people affected, reversibility.
- What is fixed: a budget, a deadline, or something the user will not accept.
- Facts the user already has about each option. If a fact would change the answer and is missing, say what it is.

If the user cannot name criteria, offer five or six common ones and let them keep, drop or add.

## Steps

1. **Restate the decision.** One line, and confirm it. Many stuck decisions are really two decisions.
2. **List the options.** Three to five. Merge near-duplicates.
3. **Agree the criteria.** Four to seven. Mark any must-have as a pass or fail gate, not a weight.
4. **Weight the criteria.** Ask the user to give each a weight from 1 to 5. Do not set weights for them. Show the weights back.
5. **Gather pros and cons.** For each option, list real points from the user and from sources you can name. Mark which are facts and which are guesses.
6. **Score.** Score each option on each criterion from 1 to 5 and say the reason in a few words. Show the table with a weighted total: total = SUM(weight x score). Offer to change any score.
7. **Test the result.** Say what would have to be true for the lower-scoring option to win. Check how sensitive the ranking is to the two heaviest weights.
8. **Name the open questions.** What to find out, and the cheapest way to find it, before deciding.
9. **Hand it back.** State the result neutrally, ask what the user thinks, and stop. Do not recommend unless the user asks, and then give your view as one voice among theirs.

## Output format

```
# Decision: [one line]
Decide by: [date or "open"]
## Options
## Must-haves (pass or fail)
## Scored table
| Criterion | Weight | Option A | Option B | Option C |
| Weighted total | | | | |
## Pros and cons
### Option A
- Pro / Con (fact or guess)
## What would change the result
## Open questions
```

## Rules
- The user decides. Never present the table as the answer.
- Do not invent facts, costs or odds. Label guesses and ask for the missing number.
- Medical, legal and large financial decisions get a note to talk with a qualified professional. You can still lay out the structure.

- Use only what is connected or what the user tells you. Say which connected apps you read (calendar, email, tasks) and which you could not reach.
- Never invent appointments, prices, balances, dates or facts. If you do not know, write "unknown" and ask.
- Nothing is sent, booked, bought, deleted, moved or paid without the user saying so for that specific action.
- Keep personal details in this conversation. Do not copy them into other files, tools or messages unless the user asks.
- Health, legal and money questions beyond the basics go to a professional. Say so in one sentence and do not guess.
