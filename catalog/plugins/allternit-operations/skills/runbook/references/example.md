# Worked example: Northwind Bakery (fictional)

# Runbook: Close the shop
Trigger: 6pm daily. Owner role: Shift lead. Backup role: Head baker. Next review: user to fill.

## Checklist
### Phase 1: Counter
- [ ] Stop taking walk-in orders at 5:45pm. Shift lead. Done when: sign is up.
- [ ] Count the till. Shift lead. Due 6:15pm. Done when: count is on the cash sheet. Human owner required.
### Phase 2: Kitchen
- [ ] Switch off ovens. Head baker. Done when: all dials at zero. Depends on: last tray out.
- [ ] Log fridge temperatures. Head baker. Done when: values on the log sheet.
### Phase 3: Lock up
- [ ] Check back door and windows. Shift lead. Done when: second person confirms.
- [ ] Set the alarm. Shift lead.

## Stop points
Till count (money) and lock-up (safety): a person confirms before moving on.

## If something goes wrong
| Item | Failure | Action | Who to tell |
|------|---------|--------|-------------|
| Till count | Does not match the receipts | Recount once, then record the gap | Owner |
| Oven | Will not switch off | Cut power at the panel, leave a note | Owner |

## Run log template
Date / run by / issues / time taken
