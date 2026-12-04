//! Process-wide "the bot_events ledger just grew" signal.
//!
//! The ledger append (`bot_event_routes`) calls `notify()` after its commit;
//! SSE streams (`events_feed`, `board_stream_routes`) call `Waiter::wait` instead
//! of sleeping on a poll tick. The signal is a wake-up only, never data: a woken
//! stream re-reads the DB from its own cursor. A missed signal (receiver lag,
//! a writer that bypasses the append function) is covered by the fallback tick.

use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::watch;

/// Longest a stream sleeps without a signal.
pub const FALLBACK: Duration = Duration::from_secs(30);

fn sender() -> &'static watch::Sender<u64> {
    static TX: OnceLock<watch::Sender<u64>> = OnceLock::new();
    TX.get_or_init(|| watch::channel(0).0)
}

fn board_sender() -> &'static watch::Sender<u64> {
    static TX: OnceLock<watch::Sender<u64>> = OnceLock::new();
    TX.get_or_init(|| watch::channel(0).0)
}

/// Call after a board_items row is inserted, updated or deleted.
pub fn notify_board() {
    board_sender().send_modify(|n| *n = n.wrapping_add(1));
}

/// Wakes on board writes only (the board stream also subscribes to the ledger).
pub fn subscribe_board() -> Waiter {
    Waiter(board_sender().subscribe())
}

/// Call after a ledger row is committed.
pub fn notify() {
    sender().send_modify(|n| *n = n.wrapping_add(1));
}

pub struct Waiter(watch::Receiver<u64>);

/// Subscribe before reading the ledger, so an append that lands during the read is not lost.
pub fn subscribe() -> Waiter {
    Waiter(sender().subscribe())
}

impl Waiter {
    /// Resolves on the next append since the last wait, or after `fallback`. Cancel-safe.
    pub async fn wait(&mut self, fallback: Duration) {
        let _ = tokio::time::timeout(fallback, self.0.changed()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::Instant;

    #[tokio::test(start_paused = true)]
    async fn an_append_wakes_a_waiting_stream_without_a_poll_tick() {
        let mut w = subscribe();
        let start = Instant::now();
        let waiter = tokio::spawn(async move {
            w.wait(FALLBACK).await;
            Instant::now()
        });
        // Let the waiter park, then append. No time is advanced past the fallback tick.
        tokio::task::yield_now().await;
        notify();
        let woke_at = waiter.await.unwrap();
        assert!(woke_at - start < Duration::from_millis(200), "woke after {:?}", woke_at - start);
    }

    #[tokio::test(start_paused = true)]
    async fn an_append_during_a_read_is_not_lost_and_silence_falls_back() {
        let mut w = subscribe();
        notify(); // lands before the stream waits
        let start = Instant::now();
        w.wait(FALLBACK).await;
        assert!(Instant::now() - start < Duration::from_millis(200));
        // No further append: the fallback tick releases it.
        w.wait(FALLBACK).await;
        assert!(Instant::now() - start >= FALLBACK);
    }

    #[tokio::test(start_paused = true)]
    async fn a_board_write_wakes_the_board_waiter() {
        let mut w = subscribe_board();
        let start = Instant::now();
        let waiter = tokio::spawn(async move {
            w.wait(FALLBACK).await;
            Instant::now()
        });
        tokio::task::yield_now().await;
        notify_board();
        let woke_at = waiter.await.unwrap();
        assert!(woke_at - start < Duration::from_millis(200));
    }
}
