# Native pad compatibility in the takeover

Source-only companion to H2 supported_views; full native H2 remains incomplete.

iOS PadView/normalization now preserves al through decode/encode rather than coercing it to pad. The existing pad-only card shows Pad without discarding the stored Al value. Android already stores the raw view string; its Pad/List selector now presents Pad when the stored value is al, preserving the model until an explicit selection.

Added Swift round-trip regression coverage. Tests/builds have not run. Source/caller review and whitespace checks only. No new rail tabs. These changes are in the P3 worktree only to retain a coordinator-owned companion patch; the Drive worker does not own or edit them.
