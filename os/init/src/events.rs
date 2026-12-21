//! Event socket logic (no syscalls, plan step 158). The socket itself
//! (`/run/allternit/events.sock`) and the sampler thread are in linux.rs.
//!
//! PID 1 publishes one JSON object per line. Every line carries the envelope
//!
//! ```text
//! {"v":1,"seq":<n>,"mono_ms":<ms since PID 1 started>,"at":<unix secs>,"kind":"<kind>",...}
//! ```
//!
//! `seq` grows by one per published event (a `dropped` line has `seq` 0: it is per subscriber).
//! `mono_ms` is monotonic (use it for time windows; `at` jumps when the clock syncs). Kinds:
//!
//! ```text
//! service_exit     name, code (int|null), signal (int|null), uptime_ms, restart (bool)
//! service_restart  name, pid, ok
//! slot             state "booting"|"confirmed"|"rollback", slot, from|null, reason|null, tries|null
//! disk_low         mount, free_bytes, total_bytes, free_pct
//! memory_pressure  source "psi"|"meminfo", some_avg10|null, full_avg10|null,
//!                  available_bytes|null, total_bytes|null
//! heal             action, ok, detail          (an act PID 1 did for the heal loop)
//! dropped          count                       (this subscriber fell behind; count lines lost)
//! ```
//!
//! Subscribers connect and read; they never write. A new subscriber first gets the last
//! [`HISTORY_CAP`] events (so a service that starts late still sees the boot's slot events), then
//! live ones. Each subscriber has its own queue of at most [`QUEUE_CAP`] lines: when it is full
//! the oldest line is dropped and counted, so a slow or stuck reader never blocks PID 1. At most
//! [`MAX_SUBSCRIBERS`] at a time.

use crate::control::{DESKTOP_UID, LOOPS_UID};
use serde_json::{json, Map, Value};
use std::collections::VecDeque;

pub const EVENTS_SOCK: &str = "/run/allternit/events.sock";
/// Envelope version (`"v"`).
pub const SCHEMA: u64 = 1;
/// Lines one subscriber may have waiting before the oldest is dropped.
pub const QUEUE_CAP: usize = 256;
/// Recent events replayed to a new subscriber.
pub const HISTORY_CAP: usize = 64;
pub const MAX_SUBSCRIBERS: usize = 8;
/// How often PID 1 samples /state free space and memory pressure.
pub const SAMPLE_SECS: u64 = 30;
/// /state is low when less than this share is free ...
pub const DISK_LOW_PCT: f64 = 10.0;
/// ... or fewer than this many bytes are free.
pub const DISK_LOW_BYTES: u64 = 512 << 20;
/// While the disk stays low, `disk_low` is repeated at most this often.
pub const DISK_REPEAT_SECS: u64 = 600;
/// Memory is under pressure when PSI `some avg10` is at least this ...
pub const MEM_PSI_SOME_AVG10: f64 = 20.0;
/// ... or (no PSI) MemAvailable is below this share of MemTotal.
pub const MEM_LOW_PCT: f64 = 10.0;
pub const MEM_REPEAT_SECS: u64 = 300;

/// Who may subscribe: root, the desktop (allternit-api, a later Control Center view) and the
/// loops service. Anyone else is closed without a line.
pub fn may_subscribe(uid: u32) -> bool {
    uid == 0 || uid == DESKTOP_UID || uid == LOOPS_UID
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotState {
    Booting,
    Confirmed,
    Rollback,
}

impl SlotState {
    pub fn as_str(self) -> &'static str {
        match self {
            SlotState::Booting => "booting",
            SlotState::Confirmed => "confirmed",
            SlotState::Rollback => "rollback",
        }
    }
    pub fn parse(s: &str) -> Option<SlotState> {
        match s {
            "booting" => Some(SlotState::Booting),
            "confirmed" => Some(SlotState::Confirmed),
            "rollback" => Some(SlotState::Rollback),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    ServiceExit { name: String, code: Option<i32>, signal: Option<i32>, uptime_ms: u64, restart: bool },
    ServiceRestart { name: String, pid: i32, ok: bool },
    Slot { state: SlotState, slot: String, from: Option<String>, reason: Option<String>, tries: Option<u32> },
    DiskLow { mount: String, free_bytes: u64, total_bytes: u64, free_pct: f64 },
    MemoryPressure {
        source: String,
        some_avg10: Option<f64>,
        full_avg10: Option<f64>,
        available_bytes: Option<u64>,
        total_bytes: Option<u64>,
    },
    Heal { action: String, ok: bool, detail: String },
    Dropped { count: u64 },
}

impl Event {
    pub fn kind(&self) -> &'static str {
        match self {
            Event::ServiceExit { .. } => "service_exit",
            Event::ServiceRestart { .. } => "service_restart",
            Event::Slot { .. } => "slot",
            Event::DiskLow { .. } => "disk_low",
            Event::MemoryPressure { .. } => "memory_pressure",
            Event::Heal { .. } => "heal",
            Event::Dropped { .. } => "dropped",
        }
    }

    /// A crash: a non-zero exit code or any signal.
    pub fn is_crash_of(&self, service: &str) -> bool {
        matches!(self, Event::ServiceExit { name, code, .. } if name == service && *code != Some(0))
    }

    fn fields(&self) -> Value {
        match self {
            Event::ServiceExit { name, code, signal, uptime_ms, restart } => {
                json!({"name": name, "code": code, "signal": signal, "uptime_ms": uptime_ms, "restart": restart})
            }
            Event::ServiceRestart { name, pid, ok } => json!({"name": name, "pid": pid, "ok": ok}),
            Event::Slot { state, slot, from, reason, tries } => {
                json!({"state": state.as_str(), "slot": slot, "from": from, "reason": reason, "tries": tries})
            }
            Event::DiskLow { mount, free_bytes, total_bytes, free_pct } => {
                json!({"mount": mount, "free_bytes": free_bytes, "total_bytes": total_bytes, "free_pct": free_pct})
            }
            Event::MemoryPressure { source, some_avg10, full_avg10, available_bytes, total_bytes } => json!({
                "source": source, "some_avg10": some_avg10, "full_avg10": full_avg10,
                "available_bytes": available_bytes, "total_bytes": total_bytes,
            }),
            Event::Heal { action, ok, detail } => json!({"action": action, "ok": ok, "detail": detail}),
            Event::Dropped { count } => json!({"count": count}),
        }
    }

    fn from_fields(kind: &str, v: &Value) -> Option<Event> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        let opt_s = |k: &str| match v.get(k) {
            None | Some(Value::Null) => Some(None),
            Some(Value::String(x)) => Some(Some(x.clone())),
            Some(_) => None,
        };
        let u = |k: &str| v.get(k).and_then(Value::as_u64);
        let opt_u = |k: &str| match v.get(k) {
            None | Some(Value::Null) => Some(None),
            Some(x) => x.as_u64().map(Some),
        };
        let opt_i32 = |k: &str| match v.get(k) {
            None | Some(Value::Null) => Some(None),
            Some(x) => x.as_i64().and_then(|n| i32::try_from(n).ok()).map(Some),
        };
        let opt_f = |k: &str| match v.get(k) {
            None | Some(Value::Null) => Some(None),
            Some(x) => x.as_f64().map(Some),
        };
        let b = |k: &str| v.get(k).and_then(Value::as_bool);
        Some(match kind {
            "service_exit" => Event::ServiceExit {
                name: s("name")?,
                code: opt_i32("code")?,
                signal: opt_i32("signal")?,
                uptime_ms: u("uptime_ms")?,
                restart: b("restart")?,
            },
            "service_restart" => Event::ServiceRestart {
                name: s("name")?,
                pid: v.get("pid").and_then(Value::as_i64).and_then(|n| i32::try_from(n).ok())?,
                ok: b("ok")?,
            },
            "slot" => Event::Slot {
                state: SlotState::parse(&s("state")?)?,
                slot: s("slot")?,
                from: opt_s("from")?,
                reason: opt_s("reason")?,
                tries: opt_u("tries")?.map(|t| u32::try_from(t).unwrap_or(u32::MAX)),
            },
            "disk_low" => Event::DiskLow {
                mount: s("mount")?,
                free_bytes: u("free_bytes")?,
                total_bytes: u("total_bytes")?,
                free_pct: v.get("free_pct").and_then(Value::as_f64)?,
            },
            "memory_pressure" => Event::MemoryPressure {
                source: s("source")?,
                some_avg10: opt_f("some_avg10")?,
                full_avg10: opt_f("full_avg10")?,
                available_bytes: opt_u("available_bytes")?,
                total_bytes: opt_u("total_bytes")?,
            },
            "heal" => Event::Heal { action: s("action")?, ok: b("ok")?, detail: s("detail")? },
            "dropped" => Event::Dropped { count: u("count")? },
            _ => return None,
        })
    }
}

/// One line on the socket.
#[derive(Debug, Clone, PartialEq)]
pub struct Envelope {
    pub seq: u64,
    pub mono_ms: u64,
    pub at: u64,
    pub event: Event,
}

impl Envelope {
    /// The JSON line, without the trailing newline.
    pub fn to_line(&self) -> String {
        let mut m = Map::new();
        m.insert("v".into(), json!(SCHEMA));
        m.insert("seq".into(), json!(self.seq));
        m.insert("mono_ms".into(), json!(self.mono_ms));
        m.insert("at".into(), json!(self.at));
        m.insert("kind".into(), json!(self.event.kind()));
        if let Value::Object(f) = self.event.fields() {
            for (k, v) in f {
                m.insert(k, v);
            }
        }
        Value::Object(m).to_string()
    }

    /// Parse one line. Another schema version, an unknown kind or a missing field is None (a
    /// reader skips it).
    pub fn parse(line: &str) -> Option<Envelope> {
        let v: Value = serde_json::from_str(line.trim()).ok()?;
        if v.get("v").and_then(Value::as_u64) != Some(SCHEMA) {
            return None;
        }
        let kind = v.get("kind").and_then(Value::as_str)?;
        Some(Envelope {
            seq: v.get("seq").and_then(Value::as_u64)?,
            mono_ms: v.get("mono_ms").and_then(Value::as_u64)?,
            at: v.get("at").and_then(Value::as_u64)?,
            event: Event::from_fields(kind, &v)?,
        })
    }
}

struct Sub {
    id: u64,
    q: VecDeque<String>,
    dropped: u64,
}

impl Sub {
    /// Queue a line; when full drop the oldest and count it. Never blocks, never grows past cap.
    fn push(&mut self, line: String) {
        if self.q.len() >= QUEUE_CAP {
            self.q.pop_front();
            self.dropped += 1;
        }
        self.q.push_back(line);
    }
}

/// The publisher side: history plus one bounded queue per subscriber. PID 1 holds it in a
/// mutex; every method is O(subscribers + queue) and does no I/O.
pub struct Hub {
    next_seq: u64,
    next_id: u64,
    history: VecDeque<String>,
    subs: Vec<Sub>,
}

impl Default for Hub {
    fn default() -> Self {
        Hub::new()
    }
}

impl Hub {
    pub const fn new() -> Hub {
        Hub { next_seq: 1, next_id: 1, history: VecDeque::new(), subs: Vec::new() }
    }

    /// Publish `event`; returns the line (for the console log, if the caller wants it).
    pub fn publish(&mut self, event: Event, mono_ms: u64, at: u64) -> String {
        let line = Envelope { seq: self.next_seq, mono_ms, at, event }.to_line();
        self.next_seq = self.next_seq.wrapping_add(1);
        if self.history.len() >= HISTORY_CAP {
            self.history.pop_front();
        }
        self.history.push_back(line.clone());
        for s in self.subs.iter_mut() {
            s.push(line.clone());
        }
        line
    }

    /// A new subscriber id with the history queued, or None when [`MAX_SUBSCRIBERS`] are connected.
    pub fn subscribe(&mut self) -> Option<u64> {
        if self.subs.len() >= MAX_SUBSCRIBERS {
            return None;
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let mut sub = Sub { id, q: VecDeque::new(), dropped: 0 };
        for l in &self.history {
            sub.push(l.clone());
        }
        self.subs.push(sub);
        Some(id)
    }

    pub fn unsubscribe(&mut self, id: u64) {
        self.subs.retain(|s| s.id != id);
    }

    pub fn subscribers(&self) -> usize {
        self.subs.len()
    }

    /// Whether `id` has lines waiting (false for an unknown id).
    pub fn pending(&self, id: u64) -> bool {
        self.subs.iter().any(|s| s.id == id && (!s.q.is_empty() || s.dropped > 0))
    }

    /// Take everything queued for `id`: a `dropped` line first when lines were lost. None for an
    /// unknown id (unsubscribed).
    pub fn drain(&mut self, id: u64, mono_ms: u64, at: u64) -> Option<Vec<String>> {
        let s = self.subs.iter_mut().find(|s| s.id == id)?;
        let mut out = Vec::with_capacity(s.q.len() + 1);
        if s.dropped > 0 {
            out.push(Envelope { seq: 0, mono_ms, at, event: Event::Dropped { count: s.dropped } }.to_line());
            s.dropped = 0;
        }
        out.extend(s.q.drain(..));
        Some(out)
    }
}

/// Free share of /state in percent when it counts as low (see [`DISK_LOW_PCT`],
/// [`DISK_LOW_BYTES`]); None when it is fine or the size is unknown.
pub fn disk_low(free_bytes: u64, total_bytes: u64) -> Option<f64> {
    if total_bytes == 0 {
        return None;
    }
    let pct = free_bytes as f64 * 100.0 / total_bytes as f64;
    (pct < DISK_LOW_PCT || free_bytes < DISK_LOW_BYTES).then_some(pct)
}

/// `/proc/pressure/memory`: (some avg10, full avg10).
pub fn parse_psi(text: &str) -> Option<(f64, Option<f64>)> {
    let avg10 = |prefix: &str| {
        text.lines()
            .find(|l| l.starts_with(prefix))
            .and_then(|l| l.split_whitespace().find_map(|w| w.strip_prefix("avg10=")))
            .and_then(|n| n.parse::<f64>().ok())
    };
    Some((avg10("some ")?, avg10("full ")))
}

/// `/proc/meminfo`: (MemAvailable, MemTotal) in bytes.
pub fn parse_meminfo(text: &str) -> Option<(u64, u64)> {
    let kb = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|n| n.parse::<u64>().ok())
            .map(|n| n.saturating_mul(1024))
    };
    Some((kb("MemAvailable:")?, kb("MemTotal:")?))
}

/// Whether a memory sample counts as pressure: PSI when the kernel has it, else MemAvailable.
pub fn memory_pressed(psi_some_avg10: Option<f64>, available: Option<u64>, total: Option<u64>) -> bool {
    match (psi_some_avg10, available, total) {
        (Some(some), _, _) => some >= MEM_PSI_SOME_AVG10,
        (None, Some(a), Some(t)) if t > 0 => (a as f64) * 100.0 / (t as f64) < MEM_LOW_PCT,
        _ => false,
    }
}

/// Rate limit for repeated samples: due when never sent or `every` seconds have passed.
pub fn due(last: Option<u64>, now_secs: u64, every: u64) -> bool {
    last.map_or(true, |l| now_secs.saturating_sub(l) >= every)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exit(name: &str, code: Option<i32>, signal: Option<i32>) -> Event {
        Event::ServiceExit { name: name.into(), code, signal, uptime_ms: 1234, restart: true }
    }

    #[test]
    fn event_json_round_trips() {
        let all = [
            exit("desktop", None, Some(11)),
            Event::ServiceRestart { name: "desktop".into(), pid: 4242, ok: true },
            Event::Slot { state: SlotState::Rollback, slot: "a".into(), from: Some("b".into()), reason: Some("verity".into()), tries: None },
            Event::Slot { state: SlotState::Booting, slot: "b".into(), from: None, reason: None, tries: Some(2) },
            Event::DiskLow { mount: "/state".into(), free_bytes: 100 << 20, total_bytes: 8 << 30, free_pct: 1.2 },
            Event::MemoryPressure { source: "psi".into(), some_avg10: Some(31.5), full_avg10: Some(2.0), available_bytes: None, total_bytes: None },
            Event::Heal { action: "desktop-fallback".into(), ok: true, detail: "tty1".into() },
            Event::Dropped { count: 7 },
        ];
        for (i, ev) in all.into_iter().enumerate() {
            let env = Envelope { seq: i as u64 + 1, mono_ms: 5000, at: 1_800_000_000, event: ev };
            let line = env.to_line();
            assert!(!line.contains('\n'), "{line}");
            assert_eq!(Envelope::parse(&line), Some(env), "{line}");
        }
    }

    #[test]
    fn event_json_shape_and_rejects() {
        let line = Envelope { seq: 3, mono_ms: 10, at: 20, event: exit("model", Some(1), None) }.to_line();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!((v["v"].as_u64(), v["kind"].as_str(), v["name"].as_str(), v["code"].as_i64()), (Some(1), Some("service_exit"), Some("model"), Some(1)));
        assert!(v["signal"].is_null());
        for bad in [
            "",
            "not json",
            r#"{"v":2,"seq":1,"mono_ms":1,"at":1,"kind":"dropped","count":1}"#,
            r#"{"v":1,"seq":1,"mono_ms":1,"at":1,"kind":"nope"}"#,
            r#"{"v":1,"seq":1,"mono_ms":1,"at":1,"kind":"dropped"}"#,
            r#"{"v":1,"seq":1,"mono_ms":1,"at":1,"kind":"service_exit","name":"x","code":"1","signal":null,"uptime_ms":1,"restart":true}"#,
            r#"{"v":1,"seq":1,"mono_ms":1,"at":1,"kind":"slot","state":"weird","slot":"a"}"#,
        ] {
            assert_eq!(Envelope::parse(bad), None, "{bad}");
        }
        // A clean exit is not a crash; a signal or a non-zero code is.
        assert!(!exit("desktop", Some(0), None).is_crash_of("desktop"));
        assert!(exit("desktop", Some(1), None).is_crash_of("desktop"));
        assert!(exit("desktop", None, Some(9)).is_crash_of("desktop"));
        assert!(!exit("model", Some(1), None).is_crash_of("desktop"));
    }

    #[test]
    fn slow_subscriber_drops_oldest_and_never_grows() {
        let mut hub = Hub::new();
        let id = hub.subscribe().unwrap();
        let total = QUEUE_CAP + 10;
        for i in 0..total {
            hub.publish(Event::Heal { action: "t".into(), ok: true, detail: i.to_string() }, i as u64, 0);
        }
        assert!(hub.pending(id));
        let lines = hub.drain(id, 999, 0).unwrap();
        assert_eq!(lines.len(), QUEUE_CAP + 1, "cap lines plus one dropped marker");
        assert_eq!(Envelope::parse(&lines[0]).map(|e| e.event), Some(Event::Dropped { count: 10 }));
        // The newest survive: the first kept line is event number 10 (seq 11).
        assert_eq!(Envelope::parse(&lines[1]).map(|e| e.seq), Some(11));
        assert_eq!(Envelope::parse(&lines[QUEUE_CAP]).map(|e| e.seq), Some(total as u64));
        assert!(!hub.pending(id));
        assert_eq!(hub.drain(id, 0, 0), Some(vec![]));
    }

    #[test]
    fn history_replay_cap_and_unsubscribe() {
        let mut hub = Hub::new();
        for i in 0..(HISTORY_CAP + 5) {
            hub.publish(Event::Dropped { count: i as u64 }, 0, 0);
        }
        let id = hub.subscribe().unwrap();
        let lines = hub.drain(id, 0, 0).unwrap();
        assert_eq!(lines.len(), HISTORY_CAP);
        assert_eq!(Envelope::parse(&lines[0]).map(|e| e.seq), Some(6));
        hub.unsubscribe(id);
        assert_eq!(hub.drain(id, 0, 0), None);
        assert!(!hub.pending(id));
        let ids: Vec<_> = (0..MAX_SUBSCRIBERS).map(|_| hub.subscribe()).collect();
        assert!(ids.iter().all(Option::is_some));
        assert_eq!(hub.subscribe(), None, "full");
        assert_eq!(hub.subscribers(), MAX_SUBSCRIBERS);
    }

    #[test]
    fn samples() {
        assert_eq!(disk_low(50 << 30, 100 << 30), None);
        assert!(disk_low(5 << 30, 100 << 30).is_some(), "5% free");
        assert!(disk_low(100 << 20, 400 << 20).is_some(), "25% but under 512 MiB");
        assert_eq!(disk_low(1, 0), None);
        let psi = "some avg10=23.50 avg60=4.00 avg300=1.00 total=1\nfull avg10=3.00 avg60=0.00 avg300=0.00 total=0\n";
        assert_eq!(parse_psi(psi), Some((23.5, Some(3.0))));
        assert_eq!(parse_psi("garbage"), None);
        let mi = "MemTotal:        2000000 kB\nMemFree:  10 kB\nMemAvailable:     100000 kB\n";
        assert_eq!(parse_meminfo(mi), Some((100000 * 1024, 2000000 * 1024)));
        assert!(memory_pressed(Some(25.0), None, None));
        assert!(!memory_pressed(Some(5.0), Some(1), Some(100)), "psi wins over meminfo");
        assert!(memory_pressed(None, Some(5), Some(100)));
        assert!(!memory_pressed(None, Some(50), Some(100)));
        assert!(!memory_pressed(None, None, None));
        assert!(due(None, 0, 600) && due(Some(0), 600, 600) && !due(Some(100), 600, 600));
        assert!(may_subscribe(0) && may_subscribe(903) && may_subscribe(904) && !may_subscribe(902));
    }
}
