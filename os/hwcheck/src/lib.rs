//! AllternitOS hardware probe logic (plan step 136). Reads sysfs/procfs under a root path;
//! every error reads as zero / none, because this is a report, not a gate.
//!
//! Input classification rule (sysfs capability bitmaps, `/sys/class/input/event*/device/capabilities/`):
//! - keyboard: `key` bitmap has KEY_ESC(1), KEY_ENTER(28), KEY_A(30), KEY_Z(44) and KEY_SPACE(57).
//! - pointer: `rel` has REL_X(0) and REL_Y(1) and `key` has BTN_LEFT(0x110) (mouse), or
//!   `abs` has ABS_X(0) and ABS_Y(1) and `key` has BTN_LEFT(0x110) or BTN_TOUCH(0x14a)
//!   (tablet, touchscreen, touchpad).
//! A single device can count as both. Bitmaps are space-separated hex words, most
//! significant word first, each word `usize::BITS` wide (the kernel prints unsigned longs).

use std::fs;
use std::path::Path;

const KEY_ESC: usize = 1;
const KEY_ENTER: usize = 28;
const KEY_A: usize = 30;
const KEY_Z: usize = 44;
const KEY_SPACE: usize = 57;
const BTN_LEFT: usize = 0x110;
const BTN_TOUCH: usize = 0x14a;

fn read(p: &Path) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

/// Entries of `dir` whose name satisfies `pred`, sorted.
fn entries(dir: &Path, pred: impl Fn(&str) -> bool) -> Vec<std::path::PathBuf> {
    let mut v: Vec<_> = fs::read_dir(dir)
        .map(|it| {
            it.filter_map(|e| e.ok())
                .filter(|e| pred(&e.file_name().to_string_lossy()))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// Is bit `n` set in a sysfs capability bitmap string?
pub fn bit_set(bitmap: &str, n: usize) -> bool {
    let words: Vec<&str> = bitmap.split_whitespace().collect();
    let w = usize::BITS as usize;
    let idx = n / w;
    if idx >= words.len() {
        return false;
    }
    // Most significant word first, so word 0 is the last one.
    let word = words[words.len() - 1 - idx];
    match u128::from_str_radix(word, 16) {
        Ok(v) => (v >> (n % w)) & 1 == 1,
        Err(_) => false,
    }
}

/// Classify one input device from its bitmaps: (is_keyboard, is_pointer).
pub fn classify_input(key: &str, rel: &str, abs: &str) -> (bool, bool) {
    let keyboard = [KEY_ESC, KEY_ENTER, KEY_A, KEY_Z, KEY_SPACE]
        .iter()
        .all(|&b| bit_set(key, b));
    let mouse = bit_set(rel, 0) && bit_set(rel, 1) && bit_set(key, BTN_LEFT);
    let absolute = bit_set(abs, 0)
        && bit_set(abs, 1)
        && (bit_set(key, BTN_LEFT) || bit_set(key, BTN_TOUCH));
    (keyboard, mouse || absolute)
}

pub fn audio_cards(root: &Path) -> usize {
    entries(&root.join("sys/class/sound"), |n| {
        n.strip_prefix("card").is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
    })
    .len()
}

pub fn drm_outputs(root: &Path) -> usize {
    entries(&root.join("sys/class/drm"), |n| n.starts_with("card") && n.contains('-'))
        .iter()
        .filter(|p| read(&p.join("status")).as_deref() == Some("connected"))
        .count()
}

pub fn input_counts(root: &Path) -> (usize, usize) {
    let (mut kb, mut ptr) = (0, 0);
    let dirs = entries(&root.join("sys/class/input"), |n| {
        n.strip_prefix("event").is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
    });
    for d in dirs {
        let cap = d.join("device/capabilities");
        let get = |f: &str| read(&cap.join(f)).unwrap_or_default();
        let (k, p) = classify_input(&get("key"), &get("rel"), &get("abs"));
        kb += k as usize;
        ptr += p as usize;
    }
    (kb, ptr)
}

pub fn tpm_present(root: &Path) -> bool {
    root.join("sys/class/tpm/tpm0").exists() || root.join("dev/tpmrm0").exists()
}

/// `value * 100 / max`, rounded to nearest, clamped to 100; None when max is 0.
pub fn percent(value: u64, max: u64) -> Option<u64> {
    if max == 0 {
        return None;
    }
    Some(((value.min(max) * 200 + max) / (2 * max)).min(100))
}

/// Capacity of the first Battery-type power supply, or None.
pub fn battery(root: &Path) -> Option<u64> {
    for d in entries(&root.join("sys/class/power_supply"), |_| true) {
        if read(&d.join("type")).as_deref() == Some("Battery") {
            let cap: u64 = read(&d.join("capacity"))?.parse().ok()?;
            return Some(cap.min(100));
        }
    }
    None
}

pub fn backlight(root: &Path) -> Option<u64> {
    for d in entries(&root.join("sys/class/backlight"), |_| true) {
        let b: Option<u64> = read(&d.join("brightness")).and_then(|s| s.parse().ok());
        let m: Option<u64> = read(&d.join("max_brightness")).and_then(|s| s.parse().ok());
        if let (Some(b), Some(m)) = (b, m) {
            if let Some(p) = percent(b, m) {
                return Some(p);
            }
        }
    }
    None
}

pub fn bluetooth_controllers(root: &Path) -> usize {
    entries(&root.join("sys/class/bluetooth"), |n| {
        n.strip_prefix("hci").is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
    })
    .len()
}

fn opt(v: Option<u64>) -> String {
    v.map_or("none".to_string(), |p| p.to_string())
}

/// The seven report lines, in order.
pub fn report(root: &Path) -> Vec<String> {
    let (kb, ptr) = input_counts(root);
    vec![
        format!("hw: audio cards={}", audio_cards(root)),
        format!("hw: drm outputs={}", drm_outputs(root)),
        format!("hw: input keyboard={kb} pointer={ptr}"),
        format!("hw: tpm present={}", tpm_present(root) as u8),
        format!("hw: battery={}", opt(battery(root))),
        format!("hw: backlight={}", opt(backlight(root))),
        format!("hw: bluetooth controllers={}", bluetooth_controllers(root)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("hwcheck-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }
    fn put(root: &Path, rel: &str, content: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, content).unwrap();
    }
    /// Build a bitmap string with the given bits set (64-bit words, MSW first).
    fn bitmap(bits: &[usize]) -> String {
        let w = usize::BITS as usize;
        let n = bits.iter().max().map_or(1, |m| m / w + 1);
        let mut words = vec![0u64; n];
        for &b in bits {
            words[b / w] |= 1u64 << (b % w);
        }
        words.iter().rev().map(|x| format!("{x:x}")).collect::<Vec<_>>().join(" ")
    }
    fn kb_bits() -> Vec<usize> {
        vec![1, 28, 30, 44, 57]
    }

    #[test]
    fn bitmap_parsing_multiword() {
        let bm = bitmap(&[0, 63, 64, 0x110]);
        for b in [0, 63, 64, 0x110] {
            assert!(bit_set(&bm, b), "bit {b}");
        }
        assert!(!bit_set(&bm, 1));
        assert!(!bit_set(&bm, 500));
        assert!(!bit_set("zz", 0));
        assert!(!bit_set("", 0));
    }

    #[test]
    fn input_classification() {
        let key = bitmap(&kb_bits());
        assert_eq!(classify_input(&key, "0", "0"), (true, false));
        let mut mk = vec![BTN_LEFT];
        mk.extend(kb_bits());
        // mouse
        assert_eq!(classify_input(&bitmap(&[BTN_LEFT]), &bitmap(&[0, 1]), "0"), (false, true));
        // tablet with touch only
        assert_eq!(classify_input(&bitmap(&[BTN_TOUCH]), "0", &bitmap(&[0, 1])), (false, true));
        // abs without buttons (e.g. an accelerometer) is not a pointer
        assert_eq!(classify_input("0", "0", &bitmap(&[0, 1])), (false, false));
        // rel without a button (e.g. a wheel) is not a pointer
        assert_eq!(classify_input("0", &bitmap(&[0, 1]), "0"), (false, false));
        // combo device
        assert_eq!(classify_input(&bitmap(&mk), &bitmap(&[0, 1]), "0"), (true, true));
        // power button: one key only
        assert_eq!(classify_input(&bitmap(&[116]), "0", "0"), (false, false));
    }

    #[test]
    fn percent_math() {
        assert_eq!(percent(50, 100), Some(50));
        assert_eq!(percent(1, 3), Some(33));
        assert_eq!(percent(2, 3), Some(67));
        assert_eq!(percent(500, 255), Some(100));
        assert_eq!(percent(5, 0), None);
    }

    #[test]
    fn empty_root_is_zero_and_none() {
        let r = tmp("empty");
        assert_eq!(
            report(&r),
            vec![
                "hw: audio cards=0",
                "hw: drm outputs=0",
                "hw: input keyboard=0 pointer=0",
                "hw: tpm present=0",
                "hw: battery=none",
                "hw: backlight=none",
                "hw: bluetooth controllers=0",
            ]
        );
        let _ = fs::remove_dir_all(r);
    }

    #[test]
    fn full_fake_tree() {
        let r = tmp("full");
        put(&r, "sys/class/sound/card0/id", "x");
        put(&r, "sys/class/sound/card1/id", "x");
        put(&r, "sys/class/sound/timer/x", "x"); // not a card
        put(&r, "sys/class/drm/card0-Virtual-1/status", "connected\n");
        put(&r, "sys/class/drm/card0-Virtual-2/status", "connected\n");
        put(&r, "sys/class/drm/card0-Virtual-3/status", "disconnected\n");
        put(&r, "sys/class/drm/card0/dev", "x"); // the card itself, no status
        put(&r, "sys/class/drm/version", "x");
        put(&r, "sys/class/input/event0/device/capabilities/key", &bitmap(&kb_bits()));
        put(&r, "sys/class/input/event1/device/capabilities/key", &bitmap(&[BTN_LEFT]));
        put(&r, "sys/class/input/event1/device/capabilities/rel", &bitmap(&[0, 1]));
        put(&r, "sys/class/input/mouse0/x", "x"); // not an event node
        put(&r, "sys/class/tpm/tpm0/x", "x");
        put(&r, "sys/class/power_supply/AC/type", "Mains\n");
        put(&r, "sys/class/power_supply/BAT0/type", "Battery\n");
        put(&r, "sys/class/power_supply/BAT0/capacity", "87\n");
        put(&r, "sys/class/backlight/intel/brightness", "96\n");
        put(&r, "sys/class/backlight/intel/max_brightness", "192\n");
        put(&r, "sys/class/bluetooth/hci0/x", "x");
        put(&r, "sys/class/bluetooth/hci0:12/x", "x"); // connection, not a controller
        assert_eq!(
            report(&r),
            vec![
                "hw: audio cards=2",
                "hw: drm outputs=2",
                "hw: input keyboard=1 pointer=1",
                "hw: tpm present=1",
                "hw: battery=87",
                "hw: backlight=50",
                "hw: bluetooth controllers=1",
            ]
        );
        let _ = fs::remove_dir_all(r);
    }

    #[test]
    fn tpm_via_dev_node_and_bad_battery() {
        let r = tmp("tpm");
        put(&r, "dev/tpmrm0", "");
        put(&r, "sys/class/power_supply/BAT0/type", "Battery\n");
        put(&r, "sys/class/power_supply/BAT0/capacity", "n/a\n");
        assert!(tpm_present(&r));
        assert_eq!(battery(&r), None);
        let _ = fs::remove_dir_all(r);
    }
}
