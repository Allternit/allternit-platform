//! Kernel command-line switches for the Asterinas spike (plan step 34). Pure logic.
//!
//!   allternit.state=none        skip the state partition mount
//!   allternit.state=tmpfs       mount a tmpfs at /state instead (no LUKS, no TPM); `allternit.live=1`
//!                               implies it unless `allternit.state=` is set explicitly
//!   allternit.model=/some/path  point the model service's `-m` at this path
//!
//! With neither switch the config is untouched, so the Linux image behaves as before.

use crate::config::Config;

/// Applies the switches in `cmdline` to `cfg`. Returns true if anything changed.
pub fn apply(cfg: &mut Config, cmdline: &str) -> bool {
    let mut changed = false;
    for word in cmdline.split_whitespace() {
        if word == "allternit.state=none" || word == "allternit.state=tmpfs" {
            cfg.state_device = None;
            changed = true;
        } else if let Some(path) = word.strip_prefix("allternit.model=") {
            if path.is_empty() {
                continue;
            }
            for svc in cfg.services.iter_mut().filter(|s| s.name == "model") {
                if let Some(i) = svc.args.iter().position(|a| a == "-m") {
                    if i + 1 < svc.args.len() {
                        svc.args[i + 1] = path.to_string();
                        changed = true;
                    }
                }
            }
        }
    }
    changed
}

/// True when /state is a tmpfs: `allternit.state=tmpfs`, or `allternit.live=1` with no
/// `allternit.state=` word at all (an explicit `none` or `tmpfs` wins). Last `allternit.state=` wins.
pub fn state_tmpfs(cmdline: &str) -> bool {
    let mut live = false;
    let mut explicit: Option<&str> = None;
    for w in cmdline.split_whitespace() {
        if w == "allternit.live=1" {
            live = true;
        } else if let Some(v) = w.strip_prefix("allternit.state=") {
            explicit = Some(v);
        }
    }
    match explicit {
        Some(v) => v == "tmpfs",
        None => live,
    }
}

/// CI only (plan step 141): true when the command line has both `allternit.ci=1` and
/// `allternit.ci.suspend=1`. Init then suspends once, 10 s after READY.
pub fn ci_suspend(cmdline: &str) -> bool {
    let has = |w: &str| cmdline.split_whitespace().any(|x| x == w);
    has("allternit.ci=1") && has("allternit.ci.suspend=1")
}

/// CI only (plan step 149): the base URL from `allternit.ci.netupdate=<url>`, honoured only
/// when the command line also has `allternit.ci=1`. Init then runs
/// `allternit-update --fetch ci --base <url>` once after READY.
pub fn ci_netupdate(cmdline: &str) -> Option<String> {
    if !cmdline.split_whitespace().any(|x| x == "allternit.ci=1") {
        return None;
    }
    cmdline
        .split_whitespace()
        .find_map(|w| w.strip_prefix("allternit.ci.netupdate="))
        .filter(|u| !u.is_empty())
        .map(str::to_string)
}

/// CI only (plan step 161): true when the command line has `allternit.ci=1` and
/// `allternit.test.crash=desktop` and this is not a release image (the marker file exists).
/// Release images ignore the switch whatever the command line says.
pub fn test_crash_desktop(cmdline: &str, release: bool) -> bool {
    if release {
        return false;
    }
    let has = |w: &str| cmdline.split_whitespace().any(|x| x == w);
    has("allternit.ci=1") && has("allternit.test.crash=desktop")
}

/// Makes the `desktop` service run a shell that exits 1 at once (so the heal loop sees three
/// crashes in a few seconds). Returns true if a service was changed.
pub fn crash_desktop(cfg: &mut Config) -> bool {
    let mut changed = false;
    for svc in cfg.services.iter_mut().filter(|s| s.name == "desktop") {
        svc.path = "/usr/bin/dash".to_string();
        svc.args = vec!["-c".to_string(), "exit 1".to_string()];
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_config;

    fn model_path(c: &Config) -> String {
        let m = c.services.iter().find(|s| s.name == "model").unwrap();
        let i = m.args.iter().position(|a| a == "-m").unwrap();
        m.args[i + 1].clone()
    }

    #[test]
    fn ci_suspend_needs_both_flags() {
        assert!(ci_suspend("x allternit.ci=1 allternit.ci.suspend=1"));
        assert!(!ci_suspend("allternit.ci.suspend=1"));
        assert!(!ci_suspend("allternit.ci=1"));
        assert!(!ci_suspend("console=ttyS0"));
    }

    #[test]
    fn ci_netupdate_needs_ci_and_a_url() {
        let url = Some("http://10.0.2.2:8099".to_string());
        assert_eq!(ci_netupdate("x allternit.ci=1 allternit.ci.netupdate=http://10.0.2.2:8099 y"), url);
        assert_eq!(ci_netupdate("allternit.ci.netupdate=http://10.0.2.2:8099 allternit.ci=1"), url);
        assert_eq!(ci_netupdate("allternit.ci.netupdate=http://10.0.2.2:8099"), None);
        assert_eq!(ci_netupdate("allternit.ci=10 allternit.ci.netupdate=http://h"), None);
        assert_eq!(ci_netupdate("allternit.ci=1 allternit.ci.netupdate="), None);
        assert_eq!(ci_netupdate("allternit.ci=1 allternit.ci.suspend=1"), None);
    }

    #[test]
    fn no_switch_changes_nothing() {
        let mut c = default_config();
        let before = c.clone();
        assert!(!apply(&mut c, "console=ttyS0 rdinit=/sbin/init panic=-1"));
        assert_eq!(c, before);
    }

    #[test]
    fn state_none_clears_device() {
        let mut c = default_config();
        assert!(c.state_device.is_some());
        assert!(apply(&mut c, "rdinit=/sbin/init allternit.state=none"));
        assert!(c.state_device.is_none());
    }

    #[test]
    fn state_tmpfs_semantics() {
        assert!(state_tmpfs("allternit.state=tmpfs"));
        assert!(state_tmpfs("allternit.live=1"));
        assert!(state_tmpfs("allternit.live=1 allternit.state=tmpfs"));
        assert!(!state_tmpfs("allternit.live=1 allternit.state=none"));
        assert!(!state_tmpfs("allternit.state=none"));
        assert!(!state_tmpfs("console=ttyS0"));
        assert!(!state_tmpfs("allternit.live=10"));
        let mut c = default_config();
        assert!(apply(&mut c, "allternit.state=tmpfs"));
        assert!(c.state_device.is_none());
    }

    #[test]
    fn model_switch_moves_the_path() {
        let mut c = default_config();
        assert_eq!(model_path(&c), "/state/model/model.gguf");
        assert!(apply(&mut c, "allternit.model=/model/model.gguf"));
        assert_eq!(model_path(&c), "/model/model.gguf");
    }

    #[test]
    fn test_crash_needs_ci_and_not_release() {
        let cl = "allternit.ci=1 allternit.test.crash=desktop";
        assert!(test_crash_desktop(cl, false));
        assert!(!test_crash_desktop(cl, true));
        assert!(!test_crash_desktop("allternit.test.crash=desktop", false));
        assert!(!test_crash_desktop("allternit.ci=1", false));
        assert!(!test_crash_desktop("allternit.ci=1 allternit.test.crash=desktopx", false));
    }

    #[test]
    fn crash_desktop_replaces_only_the_desktop() {
        let mut c = default_config();
        assert!(!crash_desktop(&mut c));
        let mut c = crate::config::parse(
            "[[service]]\nname = \"desktop\"\npath = \"/usr/bin/cage\"\nargs = [\"-D\"]\n[[service]]\nname = \"other\"\npath = \"/x\"\n",
        )
        .unwrap();
        assert!(crash_desktop(&mut c));
        assert_eq!(c.services[0].path, "/usr/bin/dash");
        assert_eq!(c.services[0].args, vec!["-c", "exit 1"]);
        assert_eq!(c.services[1].path, "/x");
    }
}
