//! Power logic that needs no syscalls: KEY_POWER detection in raw input events and the
//! choice of the suspend state. The device and sysfs glue is in linux.rs.

/// EV_KEY event type.
pub const EV_KEY: u16 = 1;
/// KEY_POWER key code.
pub const KEY_POWER: u16 = 116;

/// Size of the kernel `struct input_event` on this target: a timeval, then type (u16),
/// code (u16) and value (i32).
pub fn input_event_size(timeval_size: usize) -> usize {
    timeval_size + 8
}

/// True if `buf` (a whole number of `struct input_event`s of `ev_size` bytes) holds a
/// KEY_POWER press (EV_KEY, code 116, value 1). Releases (0) and autorepeat (2) are ignored.
/// Trailing partial bytes are ignored.
pub fn power_key_pressed(buf: &[u8], ev_size: usize) -> bool {
    if ev_size < 8 {
        return false;
    }
    let tail = ev_size - 8;
    buf.chunks_exact(ev_size).any(|ev| {
        let ty = u16::from_ne_bytes([ev[tail], ev[tail + 1]]);
        let code = u16::from_ne_bytes([ev[tail + 2], ev[tail + 3]]);
        let val = i32::from_ne_bytes([ev[tail + 4], ev[tail + 5], ev[tail + 6], ev[tail + 7]]);
        ty == EV_KEY && code == KEY_POWER && val == 1
    })
}

/// True if the EV_KEY capability bitmap (from EVIOCGBIT) has `code` set.
pub fn key_bit_set(bitmap: &[u8], code: u16) -> bool {
    let byte = (code / 8) as usize;
    bitmap.get(byte).is_some_and(|b| b & (1 << (code % 8)) != 0)
}

/// Pick the word to write to /sys/power/state from its contents (the supported states,
/// space separated): `freeze` (s2idle) if offered, else `mem`, else none.
pub fn suspend_state(available: &str) -> Option<&'static str> {
    let has = |w: &str| available.split_whitespace().any(|s| s == w);
    if has("freeze") {
        Some("freeze")
    } else if has("mem") {
        Some("mem")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(ev_size: usize, ty: u16, code: u16, val: i32) -> Vec<u8> {
        let mut b = vec![0u8; ev_size - 8];
        b.extend_from_slice(&ty.to_ne_bytes());
        b.extend_from_slice(&code.to_ne_bytes());
        b.extend_from_slice(&val.to_ne_bytes());
        b
    }

    #[test]
    fn detects_power_press() {
        let sz = input_event_size(16);
        assert_eq!(sz, 24);
        assert!(power_key_pressed(&ev(sz, 1, 116, 1), sz));
        // press after a sync event, in one buffer
        let mut buf = ev(sz, 0, 0, 0);
        buf.extend(ev(sz, 1, 116, 1));
        assert!(power_key_pressed(&buf, sz));
    }

    #[test]
    fn ignores_release_repeat_other_keys_and_partial() {
        let sz = 24;
        assert!(!power_key_pressed(&ev(sz, 1, 116, 0), sz));
        assert!(!power_key_pressed(&ev(sz, 1, 116, 2), sz));
        assert!(!power_key_pressed(&ev(sz, 1, 30, 1), sz));
        assert!(!power_key_pressed(&ev(sz, 5, 116, 1), sz));
        assert!(!power_key_pressed(&ev(sz, 1, 116, 1)[..20], sz));
        assert!(!power_key_pressed(&[], sz));
    }

    #[test]
    fn works_with_a_16_byte_event() {
        assert!(power_key_pressed(&ev(16, 1, 116, 1), 16));
    }

    #[test]
    fn key_bitmap() {
        let mut bm = vec![0u8; 96];
        assert!(!key_bit_set(&bm, 116));
        bm[116 / 8] |= 1 << (116 % 8);
        assert!(key_bit_set(&bm, 116));
        assert!(!key_bit_set(&bm, 115));
        assert!(!key_bit_set(&bm[..4], 116));
    }

    #[test]
    fn suspend_choice() {
        assert_eq!(suspend_state("freeze mem disk\n"), Some("freeze"));
        assert_eq!(suspend_state("mem disk"), Some("mem"));
        assert_eq!(suspend_state("freeze"), Some("freeze"));
        assert_eq!(suspend_state("disk"), None);
        assert_eq!(suspend_state(""), None);
        assert_eq!(suspend_state("memory"), None);
    }
}
