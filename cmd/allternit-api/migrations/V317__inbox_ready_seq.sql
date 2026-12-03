-- V317: Ready for you v2 seq ledger (runtime-views-everywhere step 2, src/inbox_needs.rs).
--
-- `GET /inbox?scope=ready&v=2` shows every "needs you" kind Eoj picked, not only
-- `ready_action`. Those items live in their own source tables, so their
-- `readySeq` is kept here: an item gets the owner's next seq the first time a
-- v2 read sees it open, and its row is dropped once it is closed, so an item
-- that opens again gets a higher seq. The row with item_id '#high' keeps the
-- highest seq given, so pruning never lets a seq be reused. `ready_action` rows
-- keep their seq in `inbox_items.metadata`; both counters share one next-seq
-- rule. Owner scope matches `inbox_ready_seen.owner` (V314). Additive only and
-- safe to run again.
CREATE TABLE IF NOT EXISTS inbox_ready_seq (
    owner      TEXT NOT NULL,
    item_id    TEXT NOT NULL,
    seq        INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (owner, item_id)
);
