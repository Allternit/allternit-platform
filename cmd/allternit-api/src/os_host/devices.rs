//! Display brightness (sysfs backlight) and audio volume (ALSA mixer), plan step 139.
//!
//! **Volume approach:** shell out to the `amixer` binary when the userland has it (alsa-utils),
//! else report `unsupported`. No alsa crate is added. Calls go through the [`Mixer`] trait so tests
//! use a fake.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use axum::http::StatusCode;
use serde::Serialize;

// ── brightness ──────────────────────────────────────────────────────────────

#[derive(Debug, PartialEq)]
pub enum DeviceError {
    /// Nothing to control (no backlight device, no `amixer`).
    Unsupported(&'static str),
    Invalid(&'static str),
    Io(String),
}

pub fn http_error(e: &DeviceError) -> (StatusCode, &'static str, String) {
    match e {
        DeviceError::Unsupported(m) => (StatusCode::NOT_IMPLEMENTED, "unsupported", (*m).into()),
        DeviceError::Invalid(m) => (StatusCode::UNPROCESSABLE_ENTITY, "invalid_value", (*m).into()),
        DeviceError::Io(m) => (StatusCode::BAD_GATEWAY, "device_error", m.clone()),
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Brightness {
    pub device: String,
    pub percent: u8,
}

/// `raw` out of `max` as 0-100, rounded to nearest.
pub fn to_percent(raw: u64, max: u64) -> u8 {
    if max == 0 {
        return 0;
    }
    (((raw.min(max) as u128 * 100) + (max as u128 / 2)) / max as u128) as u8
}

/// A percent as a raw value. Never 0 for a request above 0 so the screen cannot go dark by
/// rounding; a request of 0 is clamped to 1 percent's worth (at least raw 1) too, because a black
/// panel with no way to see the UI is a trap.
pub fn from_percent(percent: u8, max: u64) -> u64 {
    let p = percent.min(100) as u128;
    let raw = ((p * max as u128) + 50) / 100;
    (raw as u64).clamp(1.min(max), max)
}

/// The first backlight device by name (so `intel_backlight` < `acpi_video0` is not assumed;
/// sorted order is stable).
fn backlight_dir(sys_root: &Path) -> Result<PathBuf, DeviceError> {
    let mut names: Vec<PathBuf> = std::fs::read_dir(sys_root.join("class/backlight"))
        .map_err(|_| DeviceError::Unsupported("This device has no controllable backlight."))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("max_brightness").exists())
        .collect();
    names.sort();
    names.into_iter().next().ok_or(DeviceError::Unsupported("This device has no controllable backlight."))
}

fn read_u64(p: &Path) -> Option<u64> {
    std::fs::read_to_string(p).ok()?.trim().parse().ok()
}

pub fn get_brightness(sys_root: &Path) -> Result<Brightness, DeviceError> {
    let d = backlight_dir(sys_root)?;
    let max = read_u64(&d.join("max_brightness")).ok_or(DeviceError::Io("Could not read max_brightness.".into()))?;
    let raw = read_u64(&d.join("brightness")).ok_or(DeviceError::Io("Could not read brightness.".into()))?;
    Ok(Brightness { device: d.file_name().unwrap_or_default().to_string_lossy().into(), percent: to_percent(raw, max) })
}

pub fn set_brightness(sys_root: &Path, percent: u8) -> Result<Brightness, DeviceError> {
    if percent > 100 {
        return Err(DeviceError::Invalid("percent must be 0 to 100"));
    }
    let d = backlight_dir(sys_root)?;
    let max = read_u64(&d.join("max_brightness")).ok_or(DeviceError::Io("Could not read max_brightness.".into()))?;
    let raw = from_percent(percent, max);
    std::fs::write(d.join("brightness"), raw.to_string()).map_err(|e| DeviceError::Io(format!("Could not write brightness: {e}")))?;
    get_brightness(sys_root)
}

// ── volume ──────────────────────────────────────────────────────────────────

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Volume {
    pub percent: u8,
    pub muted: bool,
}

/// Runs `amixer` with the given args and returns stdout.
#[async_trait]
pub trait Mixer: Send + Sync {
    async fn amixer(&self, args: &[&str]) -> Result<String, DeviceError>;
}

/// Pulls `[NN%]` and `[on|off]` out of `amixer sget` output. The first channel line that has a
/// percent wins.
pub fn parse_amixer(out: &str) -> Option<Volume> {
    for line in out.lines() {
        let Some(pct_end) = line.find("%]") else { continue };
        let before = &line[..pct_end];
        let Some(open) = before.rfind('[') else { continue };
        let Ok(p) = before[open + 1..].parse::<u32>() else { continue };
        let muted = line.contains("[off]");
        return Some(Volume { percent: p.min(100) as u8, muted });
    }
    None
}

const CONTROL: &str = "Master";

pub async fn get_volume(m: &dyn Mixer) -> Result<Volume, DeviceError> {
    let out = m.amixer(&["sget", CONTROL]).await?;
    parse_amixer(&out).ok_or(DeviceError::Unsupported("The mixer has no Master volume control."))
}

pub async fn set_volume(m: &dyn Mixer, percent: Option<u8>, muted: Option<bool>) -> Result<Volume, DeviceError> {
    if percent.is_none() && muted.is_none() {
        return Err(DeviceError::Invalid("send percent, muted or both"));
    }
    if let Some(p) = percent {
        if p > 100 {
            return Err(DeviceError::Invalid("percent must be 0 to 100"));
        }
        let level = format!("{p}%");
        m.amixer(&["sset", CONTROL, level.as_str()]).await?;
    }
    if let Some(mu) = muted {
        m.amixer(&["sset", CONTROL, if mu { "mute" } else { "unmute" }]).await?;
    }
    get_volume(m).await
}

pub struct AmixerBinary;

fn find_amixer() -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    for d in ["/usr/bin", "/bin", "/usr/sbin", "/sbin"] {
        dirs.push(PathBuf::from(d));
    }
    dirs.into_iter().map(|d| d.join("amixer")).find(|p| p.is_file())
}

#[async_trait]
impl Mixer for AmixerBinary {
    async fn amixer(&self, args: &[&str]) -> Result<String, DeviceError> {
        let bin = find_amixer().ok_or(DeviceError::Unsupported("Volume control needs amixer (alsa-utils), which is not installed."))?;
        let out = tokio::time::timeout(std::time::Duration::from_secs(5), tokio::process::Command::new(bin).args(args).output())
            .await
            .map_err(|_| DeviceError::Io("amixer timed out".into()))?
            .map_err(|e| DeviceError::Io(format!("amixer failed to start: {e}")))?;
        if !out.status.success() {
            // "Unable to find simple control" and "no soundcards" both mean nothing to control.
            let err = String::from_utf8_lossy(&out.stderr);
            if err.contains("Unable to find") || err.contains("cannot find card") || err.contains("No such file") {
                return Err(DeviceError::Unsupported("No audio mixer is available."));
            }
            return Err(DeviceError::Io("amixer returned an error".into()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn backlight(root: &Path, name: &str, cur: &str, max: &str) {
        let d = root.join("class/backlight").join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("brightness"), cur).unwrap();
        std::fs::write(d.join("max_brightness"), max).unwrap();
    }

    #[test]
    fn percent_math() {
        assert_eq!(to_percent(0, 255), 0);
        assert_eq!(to_percent(255, 255), 100);
        assert_eq!(to_percent(128, 255), 50);
        assert_eq!(to_percent(999, 255), 100);
        assert_eq!(to_percent(5, 0), 0);
        assert_eq!(from_percent(100, 255), 255);
        assert_eq!(from_percent(50, 255), 128);
        assert_eq!(from_percent(0, 255), 1);
        assert_eq!(from_percent(0, 0), 0);
        assert_eq!(from_percent(250, 96000), 96000);
    }

    #[test]
    fn brightness_reads_and_writes_a_fake_backlight() {
        let t = tempfile::tempdir().unwrap();
        backlight(t.path(), "intel_backlight", "48000\n", "96000\n");
        assert_eq!(get_brightness(t.path()).unwrap(), Brightness { device: "intel_backlight".into(), percent: 50 });
        let b = set_brightness(t.path(), 25).unwrap();
        assert_eq!(b.percent, 25);
        let raw = std::fs::read_to_string(t.path().join("class/backlight/intel_backlight/brightness")).unwrap();
        assert_eq!(raw, "24000");
        assert_eq!(set_brightness(t.path(), 101), Err(DeviceError::Invalid("percent must be 0 to 100")));
    }

    #[test]
    fn no_backlight_is_unsupported() {
        let t = tempfile::tempdir().unwrap();
        assert!(matches!(get_brightness(t.path()), Err(DeviceError::Unsupported(_))));
        std::fs::create_dir_all(t.path().join("class/backlight/empty")).unwrap();
        assert!(matches!(set_brightness(t.path(), 10), Err(DeviceError::Unsupported(_))));
        assert_eq!(http_error(&DeviceError::Unsupported("x")).1, "unsupported");
    }

    const SGET: &str = "Simple mixer control 'Master',0\n  Capabilities: pvolume pswitch\n  Playback channels: Front Left - Front Right\n  Limits: Playback 0 - 65536\n  Mono:\n  Front Left: Playback 32768 [50%] [on]\n  Front Right: Playback 32768 [50%] [on]\n";

    struct FakeMixer {
        calls: Mutex<Vec<String>>,
        out: Result<String, DeviceError>,
    }

    #[async_trait]
    impl Mixer for FakeMixer {
        async fn amixer(&self, args: &[&str]) -> Result<String, DeviceError> {
            self.calls.lock().unwrap().push(args.join(" "));
            match &self.out {
                Ok(s) => Ok(s.clone()),
                Err(_) => Err(DeviceError::Unsupported("Volume control needs amixer (alsa-utils), which is not installed.")),
            }
        }
    }

    #[test]
    fn amixer_output_parses() {
        assert_eq!(parse_amixer(SGET), Some(Volume { percent: 50, muted: false }));
        assert_eq!(parse_amixer("  Mono: Playback 0 [0%] [off]\n"), Some(Volume { percent: 0, muted: true }));
        assert_eq!(parse_amixer("nothing here"), None);
    }

    #[tokio::test]
    async fn volume_set_issues_the_right_amixer_calls() {
        let m = FakeMixer { calls: Mutex::new(vec![]), out: Ok(SGET.into()) };
        let v = set_volume(&m, Some(30), Some(false)).await.unwrap();
        assert_eq!(v.percent, 50); // fake always answers with the canned state
        assert_eq!(*m.calls.lock().unwrap(), vec!["sset Master 30%", "sset Master unmute", "sget Master"]);
        assert_eq!(set_volume(&m, Some(101), None).await, Err(DeviceError::Invalid("percent must be 0 to 100")));
        assert_eq!(set_volume(&m, None, None).await, Err(DeviceError::Invalid("send percent, muted or both")));
    }

    #[tokio::test]
    async fn missing_amixer_is_unsupported() {
        let m = FakeMixer { calls: Mutex::new(vec![]), out: Err(DeviceError::Io("x".into())) };
        assert!(matches!(get_volume(&m).await, Err(DeviceError::Unsupported(_))));
    }
}
