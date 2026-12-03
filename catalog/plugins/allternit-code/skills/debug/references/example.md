# Example: debugging session in northwind-orders

Symptom: `test_export_totals` fails on CI, passes locally. Python service.

```
Hypothesis log
H1  Order of rows differs on CI (dict/db ordering).
    Rule out by: print row ids on both. Result: same ids, same order. Ruled out.
H2  A currency rounding difference between Python versions.
    Rule out by: run with 3.11 and 3.12 locally. Result: both pass. Ruled out.
H3  The test depends on the local time zone.
    Rule out by: TZ=UTC pytest -k export_totals. Result: FAILS locally. Confirmed.
```

Reproduce: `TZ=UTC pytest tests/test_export.py::test_export_totals`

```
AssertionError: assert 41 == 42
  services/export/totals.py:27  day = order.created_at.date()
```

Evidence: an order created at 23:30 local (UTC-6) is 05:30 the next day in UTC.
`totals.py:27` uses `.date()` on a naive datetime, so the order lands in
the wrong day bucket when the server zone is not the shop's zone.

## Cause
`daily_totals` groups by the server's local date, not the shop's.

## Fix
Convert to `ZoneInfo(shop.tz)` before `.date()`.

## Test
`test_order_near_midnight_counts_in_shop_day` builds an order at 23:30 shop
time and asserts it appears in that day's total. It failed before the fix.

## Related
`src/reports/weekly.ts:63` has the same `toISOString().slice(0, 10)` pattern.
Fixed in the same change, with its own test.
