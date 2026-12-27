-- Who gave the order for a thread: `{kind, id, name, via}` (docs/contracts/CONTRACT-job-facts.md),
-- worked out by `order_source` from the request's credential and written once, when the thread is
-- created. NULL = not recorded: every thread from before this migration. Additive only.
ALTER TABLE bot_threads ADD COLUMN ordered_by_json TEXT;
