use allternit_init::config::{self, Action, Config, Exit, Service};
use allternit_init::control::{self, Request};
use allternit_init::events::{self, Event, Hub, SlotState};
use allternit_init::power;
use allternit_init::luks;
use allternit_init::manifest;
use allternit_init::secureboot;
use allternit_init::slot::{self, BootState};
use allternit_init::tpm::{self, Source};
use allternit_init::verity::{self, Slot, Verity};
use libc::{c_int, c_void};
use std::ffi::CString;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::os::fd::{FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CONFIG_PATH: &str = "/etc/allternit/init.toml";
const AUTH_SOCK: &str = "/run/allternit/authority.sock";
const READY_LINE: &str = "ALLTERNIT-OS READY kernel-interface=1";
/// TEST ONLY: the LUKS2 volume key of the state partition, baked into dev/CI initramfs images
/// by mkimage.sh. Anyone with the disk image has it. `mkimage --release` leaves it out and
/// writes RELEASE_MARKER instead; a release initramfs never uses it (step 146).
const STATE_KEY: &str = "/etc/allternit/TEST-ONLY-state.key";
/// Written by `mkimage --release`: no TEST key path in this image.
const RELEASE_MARKER: &str = "/etc/allternit/release";
/// Device-mapper name of the opened state partition.
const STATE_DM: &str = "state";
/// Device-mapper name of keyslot 0's area while the recovery passphrase is checked.
const KEYSLOT_DM: &str = "state-keyslot";
/// Recovery passphrase tries, and how long each waits for input (seconds; CI: 5).
const RECOVERY_TRIES: u32 = 3;
const RECOVERY_WAIT: u64 = 120;
const RECOVERY_WAIT_CI: u64 = 5;
/// The service whose clean exit means "the shell answered its first tool call" (it prints
/// `shell-tool-call ok` and exits 0 only then). That confirms the running slot.
/// TODO: a long-running shell will report health over the authority socket instead.
const HEALTH_SERVICE: &str = "shell";

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: c_int) {
    STOP.store(true, Ordering::SeqCst);
}

/// A requested power action from the power key or the control socket (0 = none).
static ACTION: AtomicU8 = AtomicU8::new(0);
const ACT_POWEROFF: u8 = 1;
const ACT_REBOOT: u8 = 2;
const ACT_SUSPEND: u8 = 3;

const CONTROL_SOCK: &str = "/run/allternit/init.sock";
/// Group video: owns brightness and rfkill files after coldplug.
const VIDEO_GID: u32 = 44;

const BOOT_LOG: &str = "/run/allternit/boot.log";

/// Append one line to /run/allternit/boot.log (best effort; /run must be mounted).
fn boot_log(line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(BOOT_LOG) {
        let _ = writeln!(f, "{line}");
    }
}

/// Print one status line to the console (stdout) and tee it to boot.log. The console
/// text is exactly what a plain println! printed before; CI gates grep it.
fn say_line(line: &str) {
    let _ = writeln!(std::io::stdout(), "{line}");
    boot_log(line);
}

macro_rules! say {
    ($($a:tt)*) => { say_line(&format!($($a)*)) };
}

fn log(msg: &str) {
    // Stdout is /dev/console once console_setup ran.
    let line = format!("init: {msg}");
    let _ = writeln!(std::io::stdout(), "{line}");
    let _ = std::io::stdout().flush();
    boot_log(&line);
}

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap_or_else(|_| CString::new("").unwrap())
}

fn mount(src: &str, target: &str, fstype: &str, flags: u64, data: &str) -> bool {
    let _ = std::fs::create_dir_all(target);
    let (s, t, f, d) = (cstr(src), cstr(target), cstr(fstype), cstr(data));
    let rc = unsafe {
        libc::mount(s.as_ptr(), t.as_ptr(), f.as_ptr(), flags as libc::c_ulong, d.as_ptr() as *const c_void)
    };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EBUSY)
}

fn mount_basics() {
    let nsd = libc::MS_NOSUID | libc::MS_NODEV;
    for (src, dst, fs, fl, data) in [
        ("proc", "/proc", "proc", nsd | libc::MS_NOEXEC, ""),
        ("sysfs", "/sys", "sysfs", nsd | libc::MS_NOEXEC, ""),
        ("devtmpfs", "/dev", "devtmpfs", libc::MS_NOSUID, "mode=0755"),
        ("tmpfs", "/run", "tmpfs", nsd, "mode=0755,size=64m"),
    ] {
        if !mount(src, dst, fs, fl as u64, data) {
            eprintln!("init: mount {dst} failed: {}", std::io::Error::last_os_error());
        }
    }
    let _ = std::fs::create_dir_all("/run/allternit");
    // PTYs for terminals (Gizzi TUI, Electron) and POSIX shared memory (Chromium).
    for (src, dst, fs, fl, data) in [
        ("devpts", "/dev/pts", "devpts", libc::MS_NOSUID | libc::MS_NOEXEC, "newinstance,ptmxmode=0666,gid=5,mode=620"),
        ("tmpfs", "/dev/shm", "tmpfs", nsd, "mode=1777"),
    ] {
        if !mount(src, dst, fs, fl as u64, data) {
            eprintln!("init: mount {dst} failed: {}", std::io::Error::last_os_error());
        }
    }
}

/// Write `add` to every `uevent` file under /sys/devices so libudev-zero and libinput see
/// the devices without udevd (plan D4). Best effort: returns (written, failed).
fn coldplug() -> (usize, usize) {
    fn walk(dir: &std::path::Path, ok: &mut usize, bad: &mut usize) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let path = e.path();
            if ft.is_dir() {
                walk(&path, ok, bad);
            } else if ft.is_file() && e.file_name() == "uevent" {
                match std::fs::OpenOptions::new()
                    .write(true)
                    .open(&path)
                    .and_then(|mut f| f.write_all(b"add"))
                {
                    Ok(()) => *ok += 1,
                    Err(_) => *bad += 1,
                }
            }
        }
    }
    let (mut ok, mut bad) = (0, 0);
    walk(std::path::Path::new("/sys/devices"), &mut ok, &mut bad);
    (ok, bad)
}

fn console_setup() {
    unsafe {
        libc::setsid();
        let fd = libc::open(cstr("/dev/console").as_ptr(), libc::O_RDWR | libc::O_NOCTTY);
        if fd >= 0 {
            libc::ioctl(fd, libc::TIOCSCTTY as _, 0);
            for t in 0..3 {
                libc::dup2(fd, t);
            }
            if fd > 2 {
                libc::close(fd);
            }
        }
        // Serial line ttyS0: 115200 8N1, best effort.
        let s = libc::open(cstr("/dev/ttyS0").as_ptr(), libc::O_RDWR | libc::O_NOCTTY | libc::O_NONBLOCK);
        if s >= 0 {
            let mut tio: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(s, &mut tio) == 0 {
                libc::cfsetispeed(&mut tio, libc::B115200);
                libc::cfsetospeed(&mut tio, libc::B115200);
                tio.c_cflag |= libc::CS8 | libc::CREAD | libc::CLOCAL;
                tio.c_cflag &= !(libc::PARENB | libc::CSTOPB);
                libc::tcsetattr(s, libc::TCSANOW, &tio);
            }
            libc::close(s);
        }
    }
}

fn set_hostname(name: &str) {
    let rc = unsafe { libc::sethostname(name.as_ptr() as *const libc::c_char, name.len() as _) };
    if rc != 0 {
        log(&format!("sethostname failed: {}", std::io::Error::last_os_error()));
    }
}

/// Key sources read while the initramfs is still the root.
struct StateKeys {
    test_key: Option<Vec<u8>>,
    release: bool,
}

fn mount_state(cfg: &Config, keys: &StateKeys, esp: bool) -> bool {
    let Some(dev) = &cfg.state_device else { return false };
    if !std::path::Path::new(dev).exists() {
        log(&format!("no state partition at {dev}, running without state"));
        return false;
    }
    let mut src = dev.clone();
    if is_luks_dev(dev) {
        match unlock_state(dev, keys, esp) {
            Some(node) => src = node,
            None => return false,
        }
    } else {
        log(&format!("state partition {dev} is not LUKS2 (unencrypted image?)"));
    }
    if mount(&src, &cfg.state_mount, &cfg.state_fstype, (libc::MS_NOSUID | libc::MS_NODEV) as u64, "") {
        log(&format!("state mounted at {}", cfg.state_mount));
        true
    } else {
        log(&format!("state mount failed: {}", std::io::Error::last_os_error()));
        false
    }
}

/// Live image (`allternit.state=tmpfs`, or `allternit.live=1`): a tmpfs at the state mount point so
/// services that expect /state work; nothing persists. Never touches LUKS or the TPM. Returns
/// nothing: on failure it logs and init continues without state (no unwrap/expect: panic=abort).
fn mount_state_tmpfs(cfg: &Config) {
    let flags = (libc::MS_NOSUID | libc::MS_NODEV) as u64;
    if !mount("tmpfs", &cfg.state_mount, "tmpfs", flags, "mode=0755,size=50%") {
        log(&format!("state: tmpfs FAIL, running without state: {}", std::io::Error::last_os_error()));
        return;
    }
    let path = cstr(&cfg.state_mount);
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    let size = if unsafe { libc::statvfs(path.as_ptr(), &mut st) } == 0 {
        (st.f_blocks as u64).saturating_mul(st.f_frsize as u64)
    } else {
        0
    };
    unsafe { libc::chmod(path.as_ptr(), 0o755) };
    log(&format!("state: tmpfs ok size={size}"));
}

/// Bring `lo` up in the root netns so 127.0.0.1 works (the model listens there until the
/// ADR-0006 private-netns + socket proxy lands).
fn loopback_up() {
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
        if fd < 0 {
            return;
        }
        let mut ifr: libc::ifreq = std::mem::zeroed();
        for (i, b) in b"lo\0".iter().enumerate() {
            ifr.ifr_name[i] = *b as libc::c_char;
        }
        ifr.ifr_ifru.ifru_flags = (libc::IFF_UP | libc::IFF_RUNNING) as libc::c_short;
        if libc::ioctl(fd, libc::SIOCSIFFLAGS as _, &ifr) != 0 {
            log(&format!("lo up failed: {}", std::io::Error::last_os_error()));
        }
        libc::close(fd);
    }
}

fn prepare_run_dirs(cfg: &Config) {
    // Socket directories: owned by the service that binds in them.
    let _ = std::fs::create_dir_all("/run/allternit/model");
    for (path, name) in [("/run/allternit", "authority"), ("/run/allternit/model", "model")] {
        if let Some(s) = cfg.services.iter().find(|s| s.name == name) {
            unsafe { libc::chown(cstr(path).as_ptr(), s.uid, s.gid) };
        }
    }
    // Desktop image: the shell-request socket directory. allternit-api (the desktop service uid)
    // binds /run/allternit/shell/request.sock here; the shell service connects through the
    // directory's group. Owner desktop uid, group shell gid, 0750, so no other uid can
    // pre-create or replace the socket (it used to be a 0666 file in /tmp).
    let desk = cfg.services.iter().find(|s| s.name == "desktop");
    let shell = cfg.services.iter().find(|s| s.name == "shell");
    if let (Some(d), Some(sh)) = (desk, shell) {
        let dir = "/run/allternit/shell";
        if std::fs::create_dir_all(dir).is_ok() {
            unsafe {
                libc::chown(cstr(dir).as_ptr(), d.uid, sh.gid);
                libc::chmod(cstr(dir).as_ptr(), 0o750);
            }
        } else {
            log(&format!("cannot create {dir}"));
        }
    }
    // XDG_RUNTIME_DIR for each non-root service uid (cage, Electron): /run/user/<uid>, 0700.
    let _ = std::fs::create_dir_all("/run/user");
    let mut seen: Vec<u32> = Vec::new();
    for s in cfg.services.iter().filter(|s| s.uid != 0) {
        if seen.contains(&s.uid) {
            continue;
        }
        seen.push(s.uid);
        let dir = format!("/run/user/{}", s.uid);
        if std::fs::create_dir_all(&dir).is_ok() {
            unsafe {
                libc::chmod(cstr(&dir).as_ptr(), 0o700);
                libc::chown(cstr(&dir).as_ptr(), s.uid, s.gid);
            }
        } else {
            log(&format!("cannot create {dir}"));
        }
    }
    // The authority's private state (device accounts, signing key): /state/authority, 0700,
    // owned by the authority service. Only on a mounted state partition; without one the
    // authority logs "device accounts off" and fails account calls closed.
    if std::path::Path::new("/state").is_dir() {
        if let Some(s) = cfg.services.iter().find(|s| s.name == "authority") {
            let dir = "/state/authority";
            if std::fs::create_dir_all(dir).is_ok() {
                unsafe {
                    libc::chmod(cstr(dir).as_ptr(), 0o700);
                    libc::chown(cstr(dir).as_ptr(), s.uid, s.gid);
                }
            } else {
                log(&format!("cannot create {dir}"));
            }
        }
    }
    // Heal loop (step 158): /state/loops (receipts, 0700) and /state/inbox (inbox items, 0750,
    // group desktop so allternit-api can read them), both owned by the loops service.
    if std::path::Path::new("/state").is_dir() {
        if let Some(s) = cfg.services.iter().find(|s| s.name == "loops") {
            for (dir, mode, gid) in [("/state/loops", 0o700, s.gid), ("/state/inbox", 0o750, control::DESKTOP_GID)] {
                if std::fs::create_dir_all(dir).is_ok() {
                    unsafe {
                        libc::chmod(cstr(dir).as_ptr(), mode);
                        libc::chown(cstr(dir).as_ptr(), s.uid, gid);
                    }
                } else {
                    log(&format!("cannot create {dir}"));
                }
            }
        }
    }
    // Model pack root (step 156a): allternit-pack (root) fills it, the model service (901) and
    // allternit-api (903) read it, so it is world-traversable 0755 like the pack's own dirs.
    if std::path::Path::new("/state").is_dir() && std::fs::create_dir_all("/state/models").is_ok() {
        unsafe { libc::chmod(cstr("/state/models").as_ptr(), 0o755) };
    }
    // Shell home on the state partition, if present.
    if let Some(s) = cfg.services.iter().find(|s| s.name == "shell") {
        if let Some((_, home)) = s.env.iter().find(|(k, _)| k == "HOME") {
            if std::fs::create_dir_all(home).is_ok() {
                unsafe { libc::chown(cstr(home).as_ptr(), s.uid, s.gid) };
            }
        }
    }
}

fn spawn(svc: &Service) -> Result<i32, String> {
    let mut cmd = Command::new(&svc.path);
    cmd.args(&svc.args).env_clear();
    cmd.env("PATH", "/usr/bin:/bin");
    for (k, v) in &svc.env {
        cmd.env(k, v);
    }
    let (uid, gid, netns) = (svc.uid, svc.gid, svc.netns);
    let groups: Vec<libc::gid_t> = svc.groups.clone();
    let tty = svc.tty.as_deref().map(cstr);
    unsafe {
        cmd.pre_exec(move || {
            if netns && libc::unshare(libc::CLONE_NEWNET) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            if let Some(t) = &tty {
                // New session, then the tty becomes stdin/stdout/stderr and the
                // controlling terminal. Opened as root, before the uid drop.
                libc::setsid();
                let fd = libc::open(t.as_ptr(), libc::O_RDWR);
                if fd < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                libc::ioctl(fd, libc::TIOCSCTTY as _, 0);
                for n in 0..3 {
                    libc::dup2(fd, n);
                }
                if fd > 2 {
                    libc::close(fd);
                }
            }
            if libc::setgroups(groups.len() as _, groups.as_ptr()) != 0
                || libc::setgid(gid) != 0
                || libc::setuid(uid) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    // Child is reaped by the waitpid(-1) loop, not by std.
    cmd.spawn().map(|c| c.id() as i32).map_err(|e| e.to_string())
}

fn wait_for_socket(path: &str, secs: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if UnixStream::connect(path).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

fn ask(class: &str) -> Option<String> {
    let mut s = UnixStream::connect(AUTH_SOCK).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    writeln!(s, r#"{{"op":"check","action":"init-self-check","class":"{class}"}}"#).ok()?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).ok()?;
    Some(line)
}

/// One allow plus one deny must come back from the authority.
fn kernel_check() -> bool {
    let allow = ask("read").map_or(false, |r| r.contains("\"decision\":\"allow\""));
    let deny = ask("money").map_or(false, |r| r.contains("\"decision\":\"deny\""));
    allow && deny
}

struct Running {
    idx: usize,
    pid: i32,
    started: Instant,
}

fn reap() -> Vec<(i32, Exit)> {
    let mut out = Vec::new();
    loop {
        let mut st: c_int = 0;
        let pid = unsafe { libc::waitpid(-1, &mut st, libc::WNOHANG) };
        if pid <= 0 {
            return out;
        }
        let exit = if libc::WIFEXITED(st) {
            Exit::Code(libc::WEXITSTATUS(st))
        } else {
            Exit::Signal(libc::WTERMSIG(st))
        };
        out.push((pid, exit));
    }
}

fn shutdown(running: &[Running], state_mounted: bool, cfg: &Config, how: c_int) -> ! {
    log("shutting down");
    for r in running {
        unsafe { libc::kill(r.pid, libc::SIGTERM) };
    }
    let end = Instant::now() + Duration::from_secs(5);
    let mut left: Vec<i32> = running.iter().map(|r| r.pid).collect();
    while !left.is_empty() && Instant::now() < end {
        for (pid, _) in reap() {
            left.retain(|p| *p != pid);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    for pid in &left {
        unsafe { libc::kill(*pid, libc::SIGKILL) };
    }
    reap();
    unsafe { libc::sync() };
    if state_mounted {
        unsafe { libc::umount2(cstr(&cfg.state_mount).as_ptr(), 0) };
    }
    unsafe {
        libc::umount2(cstr(slot::ESP_MOUNT).as_ptr(), 0);
        libc::umount2(cstr("/run").as_ptr(), 0);
        libc::sync();
        libc::reboot(how);
    }
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

// --- power key, suspend, control socket (plan step 138) --------------------------------

fn set_action(r: Request) {
    let a = match r {
        Request::Poweroff => ACT_POWEROFF,
        Request::Reboot => ACT_REBOOT,
        Request::Suspend => ACT_SUSPEND,
        // Never a power action; handle_control runs these itself.
        Request::Install { .. }
        | Request::Update { .. }
        | Request::Pack { .. }
        | Request::PackPause
        | Request::HealDesktopFallback
        | Request::HealClearCache
        | Request::PackSwitch { .. } => return,
    };
    ACTION.store(a, Ordering::SeqCst);
}

/// Let the desktop user set brightness and toggle radios: group video, mode 0664 on the
/// backlight `brightness` and rfkill `soft`/`state` files. Returns how many files changed.
fn grant_device_files() -> usize {
    let mut n = 0;
    for (dir, files) in [
        ("/sys/class/backlight", &["brightness"][..]),
        ("/sys/class/rfkill", &["soft", "state"][..]),
    ] {
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        for e in rd.flatten() {
            for f in files {
                let path = e.path().join(f);
                if !path.exists() {
                    continue;
                }
                let c = cstr(&path.to_string_lossy());
                let ok = unsafe {
                    libc::chown(c.as_ptr(), u32::MAX, VIDEO_GID) == 0 && libc::chmod(c.as_ptr(), 0o664) == 0
                };
                if ok {
                    n += 1;
                }
            }
        }
    }
    n
}

/// EVIOCGBIT(EV_KEY, len): the key capability bitmap of an input device.
fn key_bitmap(fd: c_int) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; 96];
    let req: u64 = (2u64 << 30) | ((buf.len() as u64) << 16) | ((b'E' as u64) << 8) | (0x20 + power::EV_KEY as u64);
    let r = unsafe { libc::ioctl(fd, req as _, buf.as_mut_ptr()) };
    if r < 0 { None } else { Some(buf) }
}

/// Watch every /dev/input/event* device that has KEY_POWER; on a press, request poweroff.
fn watch_power_key() {
    let ev_size = power::input_event_size(std::mem::size_of::<libc::timeval>());
    let mut open: Vec<(i32, String)> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    loop {
        if let Ok(rd) = std::fs::read_dir("/dev/input") {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if !name.starts_with("event") || seen.contains(&name) {
                    continue;
                }
                seen.push(name.clone());
                let path = format!("/dev/input/{name}");
                let fd = unsafe {
                    libc::open(cstr(&path).as_ptr(), libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC)
                };
                if fd < 0 {
                    continue;
                }
                match key_bitmap(fd) {
                    Some(bm) if power::key_bit_set(&bm, power::KEY_POWER) => open.push((fd, path)),
                    _ => unsafe {
                        libc::close(fd);
                    },
                }
            }
        }
        if open.is_empty() {
            std::thread::sleep(Duration::from_secs(2));
            continue;
        }
        let mut fds: Vec<libc::pollfd> =
            open.iter().map(|(fd, _)| libc::pollfd { fd: *fd, events: libc::POLLIN, revents: 0 }).collect();
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 2000) };
        if n <= 0 {
            continue;
        }
        let mut gone: Vec<i32> = Vec::new();
        for p in &fds {
            if p.revents & libc::POLLIN != 0 {
                let mut buf = vec![0u8; ev_size * 16];
                let got = unsafe { libc::read(p.fd, buf.as_mut_ptr() as *mut c_void, buf.len()) };
                if got > 0 && power::power_key_pressed(&buf[..got as usize], ev_size) {
                    log("power key");
                    ACTION.store(ACT_POWEROFF, Ordering::SeqCst);
                    return;
                }
            } else if p.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                gone.push(p.fd);
            }
        }
        for fd in gone {
            unsafe { libc::close(fd) };
            open.retain(|(f, _)| *f != fd);
        }
    }
}

/// The uid of the process on the other end of a unix socket (SO_PEERCRED).
fn peer_uid(s: &UnixStream) -> Option<u32> {
    let mut cred = libc::ucred { pid: 0, uid: u32::MAX, gid: u32::MAX };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let r = unsafe {
        libc::getsockopt(
            s.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut cred as *mut libc::ucred as *mut c_void,
            &mut len,
        )
    };
    if r == 0 { Some(cred.uid) } else { None }
}

/// Write one reply line. MSG_NOSIGNAL: a client that went away is an EPIPE, never a signal.
fn send_line(s: &UnixStream, line: &str) -> bool {
    let data = format!("{line}\n");
    let mut off = 0;
    while off < data.len() {
        let n = unsafe {
            libc::send(s.as_raw_fd(), data[off..].as_ptr() as *const c_void, data.len() - off, libc::MSG_NOSIGNAL)
        };
        if n <= 0 {
            return false;
        }
        off += n as usize;
    }
    true
}

/// One request: its line and, when exactly one descriptor came with it (SCM_RIGHTS), that fd
/// (close-on-exec). More than one fd: all are closed and none is returned.
fn recv_request(s: &UnixStream) -> (String, Option<OwnedFd>) {
    let mut buf = vec![0u8; control::MAX_LINE];
    // Room for one cmsghdr with a few ints, 8-byte aligned.
    let mut cbuf = [0u64; 8];
    let mut iov = libc::iovec { iov_base: buf.as_mut_ptr() as *mut c_void, iov_len: buf.len() };
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cbuf.as_mut_ptr() as *mut c_void;
    msg.msg_controllen = std::mem::size_of_val(&cbuf) as _;
    let n = unsafe { libc::recvmsg(s.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC) };
    let mut fds: Vec<OwnedFd> = Vec::new();
    if n > 0 {
        // SAFETY: walking the control buffer recvmsg just filled, with the libc CMSG macros.
        unsafe {
            let mut c = libc::CMSG_FIRSTHDR(&msg);
            while !c.is_null() {
                if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                    let data = libc::CMSG_DATA(c) as *const c_int;
                    let count = ((*c).cmsg_len as usize).saturating_sub(libc::CMSG_LEN(0) as usize) / std::mem::size_of::<c_int>();
                    for i in 0..count {
                        fds.push(OwnedFd::from_raw_fd(std::ptr::read_unaligned(data.add(i))));
                    }
                }
                c = libc::CMSG_NXTHDR(&msg, c);
            }
        }
    }
    let mut data: Vec<u8> = if n > 0 { buf[..n as usize].to_vec() } else { Vec::new() };
    // A line split over two reads: the rest comes without ancillary data.
    while n > 0 && !data.contains(&b'\n') && data.len() < control::MAX_LINE {
        let mut more = [0u8; 256];
        match (&*s).read(&mut more) {
            Ok(0) | Err(_) => break,
            Ok(k) => data.extend_from_slice(&more[..k]),
        }
    }
    let end = data.iter().position(|b| *b == b'\n').unwrap_or(data.len());
    let line = String::from_utf8_lossy(&data[..end]).into_owned();
    let fd = if fds.len() == 1 { fds.pop() } else { None };
    (line, fd)
}

fn handle_control(s: UnixStream) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let Some(uid) = peer_uid(&s) else {
        send_line(&s, "denied");
        return;
    };
    let (line, fd) = recv_request(&s);
    let (reply, act) = control::answer(uid, &line);
    match act {
        Some(Request::Install { disk, proof }) => start_install(s, disk, proof, fd),
        Some(Request::Update { channel, version, proof }) => start_update(s, channel, version, proof),
        Some(Request::Pack { digest, proof, optional, accept_gated }) => start_pack(s, digest, proof, optional, accept_gated),
        Some(Request::PackPause) => pause_pack(&s),
        Some(Request::HealDesktopFallback) => request_fallback(&s),
        Some(Request::HealClearCache) => {
            start_root_job(s, "heal clear-cache".into(), control::LOOPS_BIN, control::clear_cache_args())
        }
        Some(Request::PackSwitch { slot }) => {
            start_root_job(s, format!("pack-switch {slot}"), control::PACK_BIN, control::pack_switch_args(&slot))
        }
        Some(r) => {
            send_line(&s, reply);
            log(&format!("control request {r:?}"));
            set_action(r);
        }
        None => {
            send_line(&s, reply);
        }
    }
}

// --- install verb (PLAN-2026-12-19 D10) --------------------------------------------------

/// True while an install runs (one at a time).
static INSTALL_BUSY: AtomicBool = AtomicBool::new(false);

/// The running installer's pid and, once the reap loop saw it end, how it ended. The reap loop
/// (waitpid(-1)) owns every child, so this is how the install thread learns the exit.
struct InstallRun {
    /// A pack download (it carries a person proof). The heal loop's `pack-switch` also runs
    /// PACK_BIN but must never be stopped by `pack-pause`.
    is_pack: bool,
    pid: i32,
    exit: Option<Exit>,
}
static INSTALL: Mutex<Option<InstallRun>> = Mutex::new(None);

/// Called by the reap loop for a pid that is not a service.
fn record_install_exit(pid: i32, exit: Exit) {
    let mut g = INSTALL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(run) = g.as_mut() {
        if run.pid == pid {
            run.exit = Some(exit);
        }
    }
}

/// Frees the install slot when the install thread ends, however it ends.
struct InstallSlot;
impl Drop for InstallSlot {
    fn drop(&mut self) {
        *INSTALL.lock().unwrap_or_else(|e| e.into_inner()) = None;
        INSTALL_BUSY.store(false, Ordering::SeqCst);
    }
}

/// The read end (close-on-exec) of a pipe that holds `data`, write end closed.
fn filled_pipe(data: &[u8]) -> std::io::Result<OwnedFd> {
    let mut fds = [0 as c_int; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: pipe2 just returned these two descriptors and nothing else owns them.
    let (r, w) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    let mut w = std::fs::File::from(w);
    w.write_all(data)?;
    Ok(r)
}

/// Check what can be checked at once, answer the refusals, else run the install on its own
/// thread (the control socket keeps serving power requests meanwhile).
fn start_install(s: UnixStream, disk: String, proof: String, pass: Option<OwnedFd>) {
    let Some(pass) = pass else {
        send_line(&s, "nofd");
        return;
    };
    // A regular, executable file: std's spawn waits for a child whose exec failed, and the
    // waitpid(-1) loop could reap it first (ECHILD, a panic, and PID 1 aborts). Same risk as
    // service spawns; checked up front so exec does not fail for the obvious reason.
    let runnable = std::fs::metadata(control::INSTALL_BIN)
        .map(|m| m.is_file() && std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0)
        .unwrap_or(false);
    if !runnable {
        send_line(&s, "unsupported");
        return;
    }
    if INSTALL_BUSY.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        send_line(&s, "busy");
        return;
    }
    std::thread::spawn(move || {
        let _slot = InstallSlot;
        run_install(&s, &disk, &proof, pass);
    });
}

/// The update verb (step 151a): same one-root-job slot as the install, no passphrase fd.
fn start_update(s: UnixStream, channel: String, version: String, proof: String) {
    let runnable = std::fs::metadata(control::UPDATE_BIN)
        .map(|m| m.is_file() && std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0)
        .unwrap_or(false);
    if !runnable {
        send_line(&s, "unsupported");
        return;
    }
    if INSTALL_BUSY.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        send_line(&s, "busy");
        return;
    }
    std::thread::spawn(move || {
        let _slot = InstallSlot;
        let label = format!("update {channel} {version}");
        run_job(&s, &label, control::UPDATE_BIN, Some(&proof), None, |_, qfd| control::update_args(&channel, &version, qfd));
    });
}


/// The pack verb (step 156a): same one-root-job slot as install and update, no fd.
fn start_pack(s: UnixStream, digest: String, proof: String, optional: bool, accept_gated: bool) {
    let runnable = std::fs::metadata(control::PACK_BIN)
        .map(|m| m.is_file() && std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0)
        .unwrap_or(false);
    if !runnable {
        send_line(&s, "unsupported");
        return;
    }
    if INSTALL_BUSY.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        send_line(&s, "busy");
        return;
    }
    std::thread::spawn(move || {
        let _slot = InstallSlot;
        let label = format!("pack {digest}");
        run_job(&s, &label, control::PACK_BIN, Some(&proof), None, |_, qfd| control::pack_args(&digest, optional, accept_gated, qfd));
    });
}

/// `pack-pause`: SIGTERM the running pack job. The `pack` connection then ends `exit signal 15`;
/// the partial files stay and a new `pack` request resumes from them.
fn pause_pack(s: &UnixStream) {
    // Check the job kind and signal under the same lock so a replacement install cannot be paused.
    let job = INSTALL.lock().unwrap_or_else(|e| e.into_inner());
    let pid = job.as_ref().filter(|r| r.is_pack && r.exit.is_none()).map(|r| r.pid);
    let paused = match pid {
        Some(pid) if pid > 1 => {
            // SAFETY: signal only our active pack child.
            unsafe { libc::kill(pid, libc::SIGTERM) == 0 }
        }
        _ => false,
    };
    drop(job);
    send_line(s, if paused { "ok" } else { "idle" });
}

/// Run allternit-install as root with the passphrase fd from the client and the person proof
/// on its own pipe; stream its stdout back as `log` lines, then `exit`. A client that goes away
/// changes nothing: the installer runs to the end and init keeps draining its output.
fn run_install(s: &UnixStream, disk: &str, proof: &str, pass: OwnedFd) {
    let label = format!("install /dev/{disk}");
    run_job(s, &label, control::INSTALL_BIN, Some(proof), Some(pass), |pfd, qfd| control::install_args(disk, pfd, qfd));
}

/// The shared root job: run `bin` with the person proof on its own pipe when given (and `pass`
/// when given), stream its stdout back as `log` lines, then `exit`. `args` gets (passphrase fd
/// or -1, proof fd or -1). The heal jobs (step 158) pass no proof.
fn run_job(s: &UnixStream, label: &str, bin: &str, proof: Option<&str>, pass: Option<OwnedFd>, args: impl FnOnce(i32, i32) -> Vec<String>) {
    let proof_fd = match proof.map(|p| filled_pipe(p.as_bytes())).transpose() {
        Ok(fd) => fd,
        Err(e) => {
            send_line(s, &format!("failed proof pipe: {e}"));
            return;
        }
    };
    let (pfd, qfd) = (pass.as_ref().map_or(-1, |p| p.as_raw_fd()), proof_fd.as_ref().map_or(-1, |q| q.as_raw_fd()));
    let mut cmd = Command::new(bin);
    cmd.args(args(pfd, qfd))
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit());
    // SAFETY: only async-signal-safe calls (fcntl) between fork and exec. Clears close-on-exec
    // on exactly the two descriptors the installer is told about.
    unsafe {
        cmd.pre_exec(move || {
            for fd in [pfd, qfd] {
                if fd < 0 {
                    continue;
                }
                let flags = libc::fcntl(fd, libc::F_GETFD);
                if flags < 0 || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    // Hold the lock across spawn so the reap loop cannot see the pid before it is recorded.
    let spawned = {
        let mut g = INSTALL.lock().unwrap_or_else(|e| e.into_inner());
        let c = cmd.spawn();
        if let Ok(c) = &c {
            *g = Some(InstallRun { is_pack: bin == control::PACK_BIN && proof.is_some(), pid: c.id() as i32, exit: None });
        }
        c
    };
    // The child has its copies; ours must not linger (the passphrase pipe hits EOF only then).
    drop(pass);
    drop(proof_fd);
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            send_line(s, &format!("failed {e}"));
            return;
        }
    };
    log(&format!("{label}: started {bin} (pid {})", child.id()));
    send_line(s, "ok");
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines() {
            let Ok(line) = line else { break };
            say!("{line}");
            send_line(s, &format!("log {line}"));
        }
    }
    // Stdout closed: the installer is exiting. The reap loop records how.
    let end = Instant::now() + Duration::from_secs(600);
    let exit = loop {
        let e = INSTALL.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|r| r.exit);
        if e.is_some() || Instant::now() > end {
            break e;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let line = match exit {
        Some(Exit::Code(c)) => control::exit_line(Some(c), None),
        Some(Exit::Signal(n)) => control::exit_line(None, Some(n)),
        None => control::exit_line(None, None),
    };
    log(&format!("{label}: {bin} ended ({line})"));
    send_line(s, &line);
}

// --- heal verbs (plan step 158) -----------------------------------------------------------

fn runnable(bin: &str) -> bool {
    std::fs::metadata(bin)
        .map(|m| m.is_file() && std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0)
        .unwrap_or(false)
}

/// A root job with no proof and no fd (`heal-clear-cache`, `pack-switch`), in the shared
/// one-root-job slot, so it never runs beside an install, update or pack download.
fn start_root_job(s: UnixStream, label: String, bin: &'static str, args: Vec<String>) {
    if !runnable(bin) {
        send_line(&s, "unsupported");
        return;
    }
    if INSTALL_BUSY.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        send_line(&s, "busy");
        return;
    }
    // The guard moves into the thread; if the thread cannot start, dropping the closure drops
    // the guard and frees the slot (the client then sees EOF).
    let slot = InstallSlot;
    let spawned = std::thread::Builder::new().name("root-job".into()).spawn(move || {
        let _slot = slot;
        run_job(&s, &label, bin, None, None, move |_, _| args);
    });
    if let Err(e) = spawned {
        log(&format!("root job thread: {e}"));
    }
}

/// `heal-desktop-fallback` requests for the main loop (it owns the service table). Each waits on
/// its own one-slot channel; the main loop answers with `try_send`, so it never blocks.
static HEAL_REQS: Mutex<Vec<std::sync::mpsc::SyncSender<&'static str>>> = Mutex::new(Vec::new());

fn request_fallback(s: &UnixStream) {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    HEAL_REQS.lock().unwrap_or_else(|e| e.into_inner()).push(tx);
    let reply = rx.recv_timeout(Duration::from_secs(5)).unwrap_or("failed the supervisor did not answer");
    send_line(s, reply);
}

/// A desktop fallback in progress: the desktop's process tree is stopping; the recovery TUI
/// starts once it is gone (cage must let go of the seat and the screen first).
struct Fallback {
    desktop: usize,
    tui: usize,
    /// (pid, start time) of the desktop service and every descendant, taken when it began.
    tree: Vec<(i32, u64)>,
    deadline: Instant,
    killed: bool,
}

/// (ppid, start time in clock ticks) from /proc/<pid>/stat.
fn proc_stat(pid: i32) -> Option<(i32, u64)> {
    let t = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let close = t.rfind(')')?;
    let f: Vec<&str> = t.get(close + 1..)?.split_whitespace().collect();
    Some((f.get(1)?.parse().ok()?, f.get(19)?.parse().ok()?))
}

/// `root` and all its descendants with their start times (so a reused pid is never signalled).
fn process_tree(root: i32) -> Vec<(i32, u64)> {
    let mut procs: Vec<(i32, i32, u64)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for e in rd.flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else { continue };
            if let Some((ppid, st)) = proc_stat(pid) {
                procs.push((pid, ppid, st));
            }
        }
    }
    let mut out: Vec<(i32, u64)> = procs.iter().filter(|p| p.0 == root).map(|p| (p.0, p.2)).collect();
    let mut i = 0;
    while i < out.len() && out.len() < 4096 {
        let parent = out[i].0;
        for p in procs.iter().filter(|p| p.1 == parent) {
            if !out.iter().any(|o| o.0 == p.0) {
                out.push((p.0, p.2));
            }
        }
        i += 1;
    }
    out
}

fn same_process(pid: i32, start: u64) -> bool {
    proc_stat(pid).map(|(_, st)| st) == Some(start)
}

fn signal_tree(tree: &[(i32, u64)], sig: c_int) {
    for &(pid, start) in tree {
        if pid > 1 && same_process(pid, start) {
            // SAFETY: plain kill(2) on a pid whose start time still matches the one recorded.
            unsafe { libc::kill(pid, sig) };
        }
    }
}

/// Answer a `heal-desktop-fallback` request (main loop only).
fn begin_fallback(
    cfg: &Config,
    running: &[Running],
    held: &mut Vec<usize>,
    respawn_at: &mut Vec<(usize, Instant)>,
    fallback: &mut Option<Fallback>,
) -> &'static str {
    let Some(d) = cfg.services.iter().position(|s| s.name == control::DESKTOP_SERVICE) else { return "nodesktop" };
    let Some(t) = cfg.services.iter().position(|s| s.name == control::RECOVERY_SERVICE && s.manual) else { return "notui" };
    if fallback.is_some() || running.iter().any(|r| r.idx == t) {
        return "already";
    }
    if !held.contains(&d) {
        held.push(d);
    }
    respawn_at.retain(|(i, _)| *i != d);
    let tree = running.iter().find(|r| r.idx == d).map(|r| process_tree(r.pid)).unwrap_or_default();
    signal_tree(&tree, libc::SIGTERM);
    log(&format!("heal: desktop held until reboot, SIGTERM to {} process(es)", tree.len()));
    *fallback = Some(Fallback { desktop: d, tui: t, tree, deadline: Instant::now() + Duration::from_secs(5), killed: false });
    "ok"
}

/// Each supervisor tick: once the desktop is gone (SIGKILL after 5 s), start the recovery TUI.
fn tick_fallback(cfg: &Config, running: &mut Vec<Running>, fallback: &mut Option<Fallback>) {
    let Some(f) = fallback.as_mut() else { return };
    let now = Instant::now();
    let up = running.iter().any(|r| r.idx == f.desktop) || f.tree.iter().any(|&(p, st)| same_process(p, st));
    if up {
        if !f.killed && now >= f.deadline {
            signal_tree(&f.tree, libc::SIGKILL);
            f.killed = true;
            log("heal: desktop did not stop in 5 s, SIGKILL");
        }
        if now < f.deadline + Duration::from_secs(5) {
            return;
        }
        log("heal: desktop processes still present after SIGKILL, starting the recovery console anyway");
    }
    let t = f.tui;
    *fallback = None;
    let Some(svc) = cfg.services.get(t) else { return };
    let word = control::tty_word(svc.tty.as_deref());
    match spawn(svc) {
        Ok(pid) => {
            running.push(Running { idx: t, pid, started: Instant::now() });
            say!("heal: desktop fallback {word}");
            ci_mirror_vt(svc.tty.as_deref());
            emit(Event::Heal { action: "desktop-fallback".into(), ok: true, detail: format!("{} on {word} pid {pid}", svc.name) });
        }
        Err(e) => {
            say!("heal: desktop fallback FAIL {word} ({e})");
            emit(Event::Heal { action: "desktop-fallback".into(), ok: false, detail: format!("{} on {word}: {e}", svc.name) });
        }
    }
}

/// CI only (step 161): the recovery TUI draws on a virtual terminal, which the QEMU serial log
/// cannot see. With `allternit.ci=1` PID 1 reads the VT's text through /dev/vcsaN (header: rows,
/// cols, cursor x, y; then char+attribute per cell) for 25 s and prints every new non-blank row
/// as `ci: tty1: <text>`, so the gate can match gizzi-code's version line. Not on release images
/// (no allternit.ci=1 on their command line).
fn ci_mirror_vt(tty: Option<&str>) {
    let ci = std::fs::read_to_string("/proc/cmdline").map_or(false, |c| c.split_whitespace().any(|w| w == "allternit.ci=1"));
    let Some(n) = tty.and_then(|t| t.strip_prefix("/dev/tty")).filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) else { return };
    if !ci {
        return;
    }
    let (word, path) = (format!("tty{n}"), format!("/dev/vcsa{n}"));
    std::thread::spawn(move || {
        let mut seen: Vec<String> = Vec::new();
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(500));
            let Ok(b) = std::fs::read(&path) else { continue };
            if b.len() < 4 {
                continue;
            }
            let (rows, cols) = (b[0] as usize, b[1] as usize);
            for r in 0..rows {
                let line: String = (0..cols)
                    .map(|c| b.get(4 + 2 * (r * cols + c)).copied().unwrap_or(b' '))
                    .map(|ch| if (0x20..0x7f).contains(&ch) { ch as char } else { ' ' })
                    .collect();
                let line = line.trim().to_string();
                if !line.is_empty() && !seen.contains(&line) {
                    say!("ci: {word}: {line}");
                    seen.push(line);
                }
            }
        }
    });
}

// --- event socket (plan step 158) ----------------------------------------------------------

static HUB: Mutex<Hub> = Mutex::new(Hub::new());
static HUB_CV: Condvar = Condvar::new();
static T0: OnceLock<Instant> = OnceLock::new();

fn mono_ms() -> u64 {
    u64::try_from(T0.get_or_init(Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn unix_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Publish one event. Takes the hub lock for a queue push per subscriber; no I/O, never blocks
/// on a subscriber.
fn emit(ev: Event) {
    HUB.lock().unwrap_or_else(|e| e.into_inner()).publish(ev, mono_ms(), unix_secs());
    HUB_CV.notify_all();
}

/// Whether the subscriber hung up (poll, no wait).
fn peer_gone(s: &UnixStream) -> bool {
    let mut p = libc::pollfd { fd: s.as_raw_fd(), events: libc::POLLRDHUP, revents: 0 };
    let n = unsafe { libc::poll(&mut p, 1, 0) };
    n < 0 || (n > 0 && p.revents & (libc::POLLHUP | libc::POLLRDHUP | libc::POLLERR | libc::POLLNVAL) != 0)
}

/// One subscriber's writer thread: wait for lines, write them (2 s send timeout), leave on any
/// error or hang-up. Only this thread ever blocks on this socket.
fn serve_subscriber(s: UnixStream, id: u64) {
    let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
    loop {
        let lines = {
            let mut h = HUB.lock().unwrap_or_else(|e| e.into_inner());
            if !h.pending(id) {
                h = match HUB_CV.wait_timeout(h, Duration::from_secs(15)) {
                    Ok((g, _)) => g,
                    Err(e) => e.into_inner().0,
                };
            }
            h.drain(id, mono_ms(), unix_secs())
        };
        let Some(lines) = lines else { return };
        if lines.is_empty() {
            if peer_gone(&s) {
                break;
            }
            continue;
        }
        if !lines.iter().all(|l| send_line(&s, l)) {
            break;
        }
    }
    HUB.lock().unwrap_or_else(|e| e.into_inner()).unsubscribe(id);
}

/// Bind /run/allternit/events.sock (0660, owner root, group desktop: the loops service carries
/// group 903 too) and serve subscribers, one writer thread each, at most MAX_SUBSCRIBERS.
fn start_events_socket() {
    let path = events::EVENTS_SOCK;
    let _ = std::fs::remove_file(path);
    let l = match std::os::unix::net::UnixListener::bind(path) {
        Ok(l) => l,
        Err(e) => {
            log(&format!("events socket {path}: {e}"));
            return;
        }
    };
    unsafe {
        libc::chown(cstr(path).as_ptr(), 0, control::DESKTOP_GID);
        libc::chmod(cstr(path).as_ptr(), 0o660);
    }
    let spawned = std::thread::Builder::new().name("events".into()).spawn(move || {
        for c in l.incoming().flatten() {
            if !peer_uid(&c).map_or(false, events::may_subscribe) {
                continue;
            }
            let Some(id) = HUB.lock().unwrap_or_else(|e| e.into_inner()).subscribe() else {
                log("events: subscriber refused (full)");
                continue;
            };
            if let Err(e) = std::thread::Builder::new().name("events-sub".into()).spawn(move || serve_subscriber(c, id)) {
                log(&format!("events: subscriber thread: {e}"));
                HUB.lock().unwrap_or_else(|e| e.into_inner()).unsubscribe(id);
            }
        }
    });
    if let Err(e) = spawned {
        log(&format!("events socket thread: {e}"));
    }
}

/// (free bytes for unprivileged users, total bytes) of the filesystem holding `path`.
fn statvfs_bytes(path: &str) -> Option<(u64, u64)> {
    let c = CString::new(path).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let f = st.f_frsize as u64;
    Some(((st.f_bavail as u64).saturating_mul(f), (st.f_blocks as u64).saturating_mul(f)))
}

/// Every SAMPLE_SECS: /state free space and memory pressure; publish `disk_low` /
/// `memory_pressure` while low, rate limited (monotonic seconds).
fn sample_loop(state_mount: String, state_mounted: bool) {
    let (mut disk_last, mut mem_last): (Option<u64>, Option<u64>) = (None, None);
    loop {
        std::thread::sleep(Duration::from_secs(events::SAMPLE_SECS));
        let now = mono_ms() / 1000;
        if state_mounted {
            match statvfs_bytes(&state_mount).and_then(|(free, total)| events::disk_low(free, total).map(|p| (free, total, p))) {
                Some((free_bytes, total_bytes, free_pct)) => {
                    if events::due(disk_last, now, events::DISK_REPEAT_SECS) {
                        disk_last = Some(now);
                        emit(Event::DiskLow { mount: state_mount.clone(), free_bytes, total_bytes, free_pct });
                    }
                }
                None => disk_last = None,
            }
        }
        let psi = std::fs::read_to_string("/proc/pressure/memory").ok().and_then(|t| events::parse_psi(&t));
        let mem = std::fs::read_to_string("/proc/meminfo").ok().and_then(|t| events::parse_meminfo(&t));
        let (available, total) = (mem.map(|m| m.0), mem.map(|m| m.1));
        if events::memory_pressed(psi.map(|p| p.0), available, total) {
            if events::due(mem_last, now, events::MEM_REPEAT_SECS) {
                mem_last = Some(now);
                emit(Event::MemoryPressure {
                    source: if psi.is_some() { "psi" } else { "meminfo" }.into(),
                    some_avg10: psi.map(|p| p.0),
                    full_avg10: psi.and_then(|p| p.1),
                    available_bytes: available,
                    total_bytes: total,
                });
            }
        } else {
            mem_last = None;
        }
    }
}

/// Bind /run/allternit/init.sock (0660, group desktop) and serve it from a thread.
fn start_control_socket() {
    let _ = std::fs::remove_file(CONTROL_SOCK);
    let l = match std::os::unix::net::UnixListener::bind(CONTROL_SOCK) {
        Ok(l) => l,
        Err(e) => {
            log(&format!("control socket {CONTROL_SOCK}: {e}"));
            return;
        }
    };
    unsafe {
        libc::chown(cstr(CONTROL_SOCK).as_ptr(), 0, control::DESKTOP_GID);
        libc::chmod(cstr(CONTROL_SOCK).as_ptr(), 0o660);
    }
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            handle_control(c);
        }
    });
}

/// s2idle (`freeze`), or `mem` if the kernel does not offer it. Prints before and after.
fn suspend(ci_suspend: bool) {
    let avail = std::fs::read_to_string("/sys/power/state").unwrap_or_default();
    let Some(state) = power::suspend_state(&avail) else {
        log("suspend: /sys/power/state offers neither freeze nor mem");
        return;
    };
    // QMP system_wakeup wakes ACPI S3. Keep the normal policy on real devices.
    let state = if ci_suspend && avail.split_whitespace().any(|s| s == "mem") { "mem" } else { state };
    say!("power: suspending");
    let _ = std::io::stdout().flush();
    let r = std::fs::OpenOptions::new()
        .write(true)
        .open("/sys/power/state")
        .and_then(|mut f| f.write_all(state.as_bytes()));
    if let Err(e) = r {
        log(&format!("suspend ({state}) failed: {e}"));
        return;
    }
    say!("power: resumed");
}

// --- system slot: dm-verity + switch root (plan step 30a), A/B state (30b) ---------------

const SYSROOT: &str = "/sysroot";

/// Power off now. Used when no slot may boot.
fn halt() -> ! {
    let _ = std::io::stdout().flush();
    unsafe {
        libc::sync();
        libc::reboot(libc::RB_POWER_OFF);
    }
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

/// The command line names no usable slot at all: nothing can boot.
fn slot_fail(slot: &str, reason: &str) -> ! {
    say!("verity: FAIL slot={slot} ({reason})");
    log(&format!("slot {slot} is not booted and there is no slot to fall back to, powering off"));
    halt()
}

fn wait_for_path(path: &str, secs: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if std::path::Path::new(path).exists() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn mknod_dev(path: &str, kind: libc::mode_t, major: u32, minor: u32) -> Result<(), String> {
    let _ = std::fs::remove_file(path);
    let rc = unsafe { libc::mknod(cstr(path).as_ptr(), kind | 0o600, libc::makedev(major, minor)) };
    if rc == 0 {
        Ok(())
    } else {
        Err(format!("mknod {path}: {}", std::io::Error::last_os_error()))
    }
}

/// /dev/mapper/control from devtmpfs, or our own node for misc 10:236 if it is missing.
fn dm_control() -> Result<std::fs::File, String> {
    let open = |p: &str| std::fs::OpenOptions::new().read(true).write(true).open(p);
    if let Ok(f) = open("/dev/mapper/control") {
        return Ok(f);
    }
    // Not under /run: it is mounted nodev.
    let _ = std::fs::create_dir_all("/dev/mapper");
    mknod_dev("/dev/mapper/control", libc::S_IFCHR, 10, 236)?;
    open("/dev/mapper/control").map_err(|e| format!("device-mapper control: {e} (CONFIG_BLK_DEV_DM?)"))
}

fn dm_call(ctl: &std::fs::File, nr: u32, buf: &mut [u8]) -> Result<(), String> {
    let rc = unsafe { libc::ioctl(ctl.as_raw_fd(), verity::dm_ioctl_request(nr) as _, buf.as_mut_ptr()) };
    if rc == 0 {
        Ok(())
    } else {
        Err(format!("dm ioctl {nr}: {}", std::io::Error::last_os_error()))
    }
}

/// Create, load and resume one device-mapper device; returns its /dev/mapper node. The
/// ioctl buffer holding the table (a dm-crypt key for the state partition) is zeroed after.
fn dm_create(name: &str, flags: u32, sectors: u64, target: &str, params: &str) -> Result<String, String> {
    let ctl = dm_control()?;
    dm_call(&ctl, verity::DM_DEV_CREATE, &mut verity::dm_buffer(name, 0, None)?)?;
    let loaded = verity::dm_buffer(name, flags, Some((sectors, target, params))).and_then(|mut b| {
        let r = dm_call(&ctl, verity::DM_TABLE_LOAD, &mut b);
        b.fill(0);
        r
    });
    if let Err(e) = loaded {
        dm_remove(name);
        return Err(format!("table load: {e}"));
    }
    // DEV_SUSPEND without the suspend flag = resume, which makes the loaded table live.
    let mut resume = verity::dm_buffer(name, 0, None)?;
    if let Err(e) = dm_call(&ctl, verity::DM_DEV_SUSPEND, &mut resume) {
        dm_remove(name);
        return Err(e);
    }
    let (major, minor) = verity::dm_dev(&resume);
    let node = format!("/dev/mapper/{name}");
    mknod_dev(&node, libc::S_IFBLK, major, minor)?;
    Ok(node)
}

/// Best effort: drop a device-mapper device and its node (a slot that failed to verify).
fn dm_remove(name: &str) {
    if let (Ok(ctl), Ok(mut b)) = (dm_control(), verity::dm_buffer(name, 0, None)) {
        let _ = dm_call(&ctl, verity::DM_DEV_REMOVE, &mut b);
    }
    let _ = std::fs::remove_file(format!("/dev/mapper/{name}"));
}

/// Read all of `node` once; it must be exactly `want` bytes.
fn read_all(node: &str, want: u64) -> Result<(), String> {
    let mut f = std::fs::File::open(node).map_err(|e| format!("open {node}: {e}"))?;
    let mut buf = vec![0u8; 1 << 20];
    let mut total: u64 = 0;
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => total += n as u64,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(format!("read failed at byte {total}: {e}")),
        }
    }
    if total != want {
        return Err(format!("read {total} bytes, want {want}"));
    }
    Ok(())
}

/// Create a read-only dm-verity device over the slot and read all of it once, so a bad
/// block anywhere fails now (dm-verity checks blocks as they are read). Returns its node.
fn open_verity(v: &Verity) -> Result<String, String> {
    let dev = v.slot.device();
    if !wait_for_path(dev, 10) {
        return Err(format!("no partition at {dev}"));
    }
    let name = v.slot.dm_name();
    let (sectors, params) = v.table();
    let node = dm_create(name, verity::DM_READONLY_FLAG, sectors, "verity", &params)?;
    if let Err(e) = read_all(&node, v.data_bytes()) {
        dm_remove(name);
        return Err(e);
    }
    Ok(node)
}

// --- LUKS2 state partition (plan step 30b) ---------------------------------------------

/// Step 146: get the state key in `tpm::unlock_order` and open the state with it. Prints
/// `state: luks open ok` only after a key passed the LUKS2 digest and dm-crypt showed ext4.
fn unlock_state(dev: &str, keys: &StateKeys, esp: bool) -> Option<String> {
    let blob = if esp { std::fs::read(format!("{}/{}", slot::ESP_MOUNT, tpm::BLOB_PATH)).ok() } else { None };
    let has_tpm = blob.is_some() && wait_for_path(tpm::DEVICE, 3);
    if blob.is_some() && !has_tpm {
        println!("state: tpm not found (the state key is sealed on the ESP); recovery passphrase needed");
    }
    let facts = tpm::UnlockFacts { blob: blob.is_some(), tpm: has_tpm, test_key: keys.test_key.is_some(), release: keys.release };
    for source in tpm::unlock_order(facts) {
        match source {
            Source::Tpm => match unseal_state_key(blob.as_deref().unwrap_or(&[])) {
                Ok(mut key) => {
                    println!("state: tpm unseal ok");
                    let opened = open_luks(dev, &key);
                    key.fill(0);
                    match opened {
                        Ok(node) => return Some(opened_ok(node)),
                        Err(e) => println!("state: luks open FAIL ({e})"),
                    }
                }
                Err(TpmFail::Policy) => println!("state: tpm policy mismatch"),
                Err(TpmFail::Other(e)) => println!("state: tpm unseal FAIL ({e})"),
            },
            Source::TestKey => {
                let key = keys.test_key.as_deref().unwrap_or(&[]);
                match open_luks(dev, key) {
                    Ok(node) => return Some(opened_ok(node)),
                    Err(e) => println!("state: luks open FAIL ({e})"),
                }
            }
            Source::Recovery => return recovery(dev),
        }
        let _ = std::io::stdout().flush();
    }
    None
}

fn opened_ok(node: String) -> String {
    println!("state: luks open ok");
    let _ = std::io::stdout().flush();
    node
}

enum TpmFail {
    /// TPM_RC_POLICY_FAIL: PCR 7 is not what the key was sealed under.
    Policy,
    Other(String),
}

fn urandom(n: usize) -> Result<Vec<u8>, String> {
    let mut b = vec![0u8; n];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).map_err(|e| format!("/dev/urandom: {e}"))?;
    Ok(b)
}

/// Unseal `allternit/state.tpm2`; returns the volume key (the caller wipes it). Also prints
/// the NV rollback floor when the blob has a counter.
fn unseal_state_key(raw: &[u8]) -> Result<Vec<u8>, TpmFail> {
    let blob = tpm::Blob::decode(raw).map_err(TpmFail::Other)?;
    let mut dev = tpm::Device::open().map_err(|e| TpmFail::Other(e.to_string()))?;
    let nonce = urandom(32).map_err(TpmFail::Other)?;
    let mut payload = match tpm::unseal_blob(&mut dev, &blob, &nonce) {
        Ok(p) => p,
        Err(e) if e.is_policy_fail() => return Err(TpmFail::Policy),
        Err(e) => return Err(TpmFail::Other(e.to_string())),
    };
    let split = tpm::split_payload(&payload, payload.len().saturating_sub(8));
    payload.fill(0);
    let (key, base) = split.map_err(TpmFail::Other)?;
    if blob.nv_index != 0 {
        match tpm::nv_read_counter(&mut dev, blob.nv_index) {
            Ok(Some(now)) => match tpm::rollback_floor(base, now) {
                Some(floor) => println!("tpm: rollback floor={floor}"),
                None => println!("tpm: rollback counter is below its sealed base (counter replaced?)"),
            },
            Ok(None) => println!("tpm: rollback counter was never incremented"),
            Err(e) => println!("tpm: rollback counter unreadable ({e})"),
        }
    }
    Ok(key)
}

/// Ask for the keyslot 0 passphrase on tty0 (and the console, for serial-only machines),
/// RECOVERY_TRIES times. Each try derives the argon2id slot key, decrypts the keyslot area
/// through dm-crypt, AF-merges the volume key and checks it against the LUKS2 digest.
fn recovery(dev: &str) -> Option<String> {
    let hdr = match read_luks_header(dev) {
        Ok(h) => h,
        Err(e) => {
            println!("state: recovery not possible ({e}); running without state");
            return None;
        }
    };
    let ks = match luks::keyslot(&hdr) {
        Ok(k) => k,
        Err(e) => {
            println!("state: recovery not possible ({e}); running without state");
            return None;
        }
    };
    let ci = std::fs::read_to_string("/proc/cmdline").map_or(false, |c| c.split_whitespace().any(|w| w == "allternit.ci=1"));
    let wait = if ci { RECOVERY_WAIT_CI } else { RECOVERY_WAIT };
    println!("state: recovery passphrase needed (tty0, {RECOVERY_TRIES} tries)");
    let _ = std::io::stdout().flush();
    let tty = Prompt::open();
    for n in 1..=RECOVERY_TRIES {
        let Some(mut pass) = tty.read_secret(&format!("AllternitOS state recovery passphrase (try {n}/{RECOVERY_TRIES}): "), wait) else {
            println!("state: recovery passphrase: no input (try {n}/{RECOVERY_TRIES})");
            continue;
        };
        let key = recover_key(dev, &hdr, &ks, &pass);
        pass.fill(0);
        match key {
            Ok(mut k) => {
                println!("state: recovery passphrase ok");
                let opened = open_luks(dev, &k);
                k.fill(0);
                match opened {
                    Ok(node) => return Some(opened_ok(node)),
                    Err(e) => println!("state: luks open FAIL ({e})"),
                }
            }
            Err(_) => println!("state: recovery passphrase wrong (try {n}/{RECOVERY_TRIES})"),
        }
        let _ = std::io::stdout().flush();
    }
    println!("state: recovery FAIL; running without state");
    None
}

/// The volume key from keyslot 0 and `pass`, checked against the digest. Wipes everything
/// but the returned key (which the caller wipes).
fn recover_key(dev: &str, hdr: &[u8], ks: &luks::Keyslot, pass: &[u8]) -> Result<Vec<u8>, String> {
    let mut slot_key = ks.derive(pass)?;
    let table = ks.table(dev, &slot_key);
    slot_key.fill(0);
    let (sectors, params) = table?;
    let mut params = params.into_bytes();
    let made = std::str::from_utf8(&params)
        .map_err(|e| e.to_string())
        .and_then(|p| dm_create(KEYSLOT_DM, verity::DM_READONLY_FLAG, sectors, "crypt", p));
    params.fill(0);
    let node = made?;
    let mut material = vec![0u8; ks.material_len()];
    let read = std::fs::File::open(&node)
        .and_then(|mut f| f.read_exact(&mut material))
        .map_err(|e| format!("read keyslot area: {e}"));
    dm_remove(KEYSLOT_DM);
    let merged = read.and_then(|_| luks::af_merge(&material, ks.key_size, ks.stripes));
    material.fill(0);
    let mut key = merged?;
    if let Err(e) = luks::verify_key(hdr, &key) {
        key.fill(0);
        return Err(e);
    }
    Ok(key)
}

/// tty0 plus the console (fd 0), echo off while a secret is read.
struct Prompt {
    fds: Vec<c_int>,
}

impl Prompt {
    fn open() -> Prompt {
        let mut fds = Vec::with_capacity(2);
        let t = unsafe { libc::open(cstr("/dev/tty0").as_ptr(), libc::O_RDWR | libc::O_NOCTTY) };
        if t >= 0 {
            fds.push(t);
        }
        fds.push(0);
        Prompt { fds }
    }

    /// One line with echo off, from whichever fd types first; None on timeout or EOF.
    fn read_secret(&self, prompt: &str, secs: u64) -> Option<Vec<u8>> {
        let mut saved: Vec<(c_int, libc::termios)> = Vec::new();
        for &fd in &self.fds {
            unsafe {
                libc::write(fd, prompt.as_ptr() as *const c_void, prompt.len());
                let mut tio: libc::termios = std::mem::zeroed();
                if libc::tcgetattr(fd, &mut tio) == 0 {
                    saved.push((fd, tio));
                    tio.c_lflag &= !(libc::ECHO | libc::ECHONL);
                    tio.c_lflag |= libc::ICANON;
                    libc::tcsetattr(fd, libc::TCSANOW, &tio);
                    libc::tcflush(fd, libc::TCIFLUSH);
                }
            }
        }
        let line = self.read_line(secs);
        for (fd, tio) in &saved {
            unsafe {
                libc::tcsetattr(*fd, libc::TCSANOW, tio);
                libc::write(*fd, b"\n".as_ptr() as *const c_void, 1);
            }
        }
        line
    }

    fn read_line(&self, secs: u64) -> Option<Vec<u8>> {
        let end = Instant::now() + Duration::from_secs(secs);
        let mut line: Vec<u8> = Vec::with_capacity(128);
        let mut from: Option<c_int> = None;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                line.fill(0);
                return None;
            }
            let mut pfds: Vec<libc::pollfd> = self
                .fds
                .iter()
                .filter(|&&fd| from.map_or(true, |f| f == fd))
                .map(|&fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 })
                .collect();
            let rc = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, left.as_millis().min(i32::MAX as u128) as c_int) };
            if rc < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            if rc <= 0 {
                line.fill(0);
                return None;
            }
            let Some(ready) = pfds.iter().find(|p| p.revents & (libc::POLLIN | libc::POLLHUP) != 0).map(|p| p.fd) else {
                continue;
            };
            let mut buf = [0u8; 256];
            let n = unsafe { libc::read(ready, buf.as_mut_ptr() as *mut c_void, buf.len()) };
            if n <= 0 {
                buf.fill(0);
                line.fill(0);
                return None;
            }
            from = Some(ready);
            let got = &buf[..n as usize];
            let stop = got.iter().position(|&b| b == b'\n' || b == b'\r');
            line.extend_from_slice(&got[..stop.unwrap_or(got.len())]);
            buf.fill(0);
            if stop.is_some() || line.len() > 1024 {
                return Some(line);
            }
        }
    }
}

impl Drop for Prompt {
    fn drop(&mut self) {
        for &fd in &self.fds {
            if fd > 2 {
                unsafe { libc::close(fd) };
            }
        }
    }
}

fn is_luks_dev(dev: &str) -> bool {
    let mut b = [0u8; 8];
    std::fs::File::open(dev).and_then(|mut f| f.read_exact(&mut b)).is_ok() && luks::is_luks(&b)
}

/// Open the LUKS2 state partition with dm-crypt (key from the TPM, the TEST key or recovery), after
/// checking the key against the LUKS2 digest, and check that an ext4 superblock is behind it.
fn read_luks_header(dev: &str) -> Result<Vec<u8>, String> {
    let mut f = std::fs::File::open(dev).map_err(|e| format!("open {dev}: {e}"))?;
    let mut hdr = vec![0u8; luks::BIN_HEADER];
    f.read_exact(&mut hdr).map_err(|e| format!("read LUKS header: {e}"))?;
    let size = luks::header_size(&hdr)? as usize;
    hdr.resize(size, 0);
    f.read_exact(&mut hdr[luks::BIN_HEADER..]).map_err(|e| format!("read LUKS2 JSON: {e}"))?;
    Ok(hdr)
}

fn open_luks(dev: &str, key: &[u8]) -> Result<String, String> {
    let hdr = read_luks_header(dev)?;
    let mut f = std::fs::File::open(dev).map_err(|e| format!("open {dev}: {e}"))?;
    let seg = luks::parse(&hdr)?;
    // Step 31: the key must match the LUKS2 digest before dm-crypt is set up.
    luks::verify_key(&hdr, key)?;
    say!("state: luks digest ok");
    let _ = std::io::stdout().flush();
    let dev_bytes = f.seek(SeekFrom::End(0)).map_err(|e| format!("size of {dev}: {e}"))?;
    drop(f);
    let (sectors, params) = seg.table(dev, dev_bytes, key)?;
    let mut params = params.into_bytes();
    let made = std::str::from_utf8(&params)
        .map_err(|e| e.to_string())
        .and_then(|p| dm_create(STATE_DM, 0, sectors, "crypt", p));
    params.fill(0);
    let node = made?;
    let mut start = vec![0u8; 2048];
    let sb = std::fs::File::open(&node).and_then(|mut f| f.read_exact(&mut start));
    if sb.is_err() || !luks::has_ext4_magic(&start) {
        dm_remove(STATE_DM);
        return Err("no ext4 superblock behind dm-crypt (wrong key?)".into());
    }
    Ok(node)
}

fn sys_mount(src: &str, target: &str, fstype: &str, flags: libc::c_ulong, data: &str) -> Result<(), String> {
    let (s, t, f, d) = (cstr(src), cstr(target), cstr(fstype), cstr(data));
    let fp = if fstype.is_empty() { std::ptr::null() } else { f.as_ptr() };
    let rc = unsafe { libc::mount(s.as_ptr(), t.as_ptr(), fp, flags, d.as_ptr() as *const c_void) };
    if rc == 0 {
        Ok(())
    } else {
        Err(format!("mount {src} on {target}: {}", std::io::Error::last_os_error()))
    }
}

/// Mount the verified slot read-only and make it `/` (busybox switch_root order). The
/// initramfs stays in memory; services and init.toml now come from the slot.
fn switch_root(node: &str) -> Result<(), String> {
    let _ = std::fs::create_dir_all(SYSROOT);
    sys_mount(node, SYSROOT, "ext4", libc::MS_RDONLY | libc::MS_NODEV, "")?;
    for d in ["/proc", "/sys", "/dev", "/run"] {
        sys_mount(d, &format!("{SYSROOT}{d}"), "", libc::MS_MOVE, "")?;
    }
    let cd = |p: &str| {
        if unsafe { libc::chdir(cstr(p).as_ptr()) } == 0 {
            Ok(())
        } else {
            Err(format!("chdir {p}: {}", std::io::Error::last_os_error()))
        }
    };
    cd(SYSROOT)?;
    sys_mount(".", "/", "", libc::MS_MOVE, "")?;
    if unsafe { libc::chroot(cstr(".").as_ptr()) } != 0 {
        return Err(format!("chroot: {}", std::io::Error::last_os_error()));
    }
    cd("/")?;
    // The root is read-only now; /tmp needs its own tmpfs.
    let nsd = libc::MS_NOSUID | libc::MS_NODEV;
    if let Err(e) = sys_mount("tmpfs", "/tmp", "tmpfs", nsd, "mode=1777,size=64m") {
        log(&format!("{e}"));
    }
    Ok(())
}

/// What booted: the slot (None on a direct boot) and whether its state is on the ESP.
struct Booted {
    slot: Option<Slot>,
    esp: bool,
    confirmed_printed: bool,
}

fn state_path() -> String {
    format!("{}/{}", slot::ESP_MOUNT, slot::STATE_FILE)
}

/// Mount the ESP (vda1, vfat) at /run/esp. It moves with /run into the new root, so the
/// health confirm after the switch can still write the boot state.
fn mount_esp() -> bool {
    let dev = "/dev/vda1";
    if !wait_for_path(dev, 10) {
        log(&format!("no ESP at {dev}: no A/B boot state"));
        return false;
    }
    let _ = std::fs::create_dir_all(slot::ESP_MOUNT);
    let fl = libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC;
    match sys_mount(dev, slot::ESP_MOUNT, "vfat", fl, "") {
        Ok(()) => true,
        Err(e) => {
            log(&format!("{e} (CONFIG_VFAT_FS?): no A/B boot state"));
            false
        }
    }
}

fn read_boot_state() -> Option<BootState> {
    let text = std::fs::read_to_string(state_path()).ok()?;
    match BootState::parse(&text) {
        Ok(st) => Some(st),
        Err(e) => {
            log(&format!("{} is invalid ({e})", state_path()));
            None
        }
    }
}

/// Write the record: temp file, fsync, rename over the old one, fsync the directory.
fn write_boot_state(st: &BootState) -> Result<(), String> {
    let path = state_path();
    let dir = std::path::Path::new(&path).parent().map(|p| p.to_path_buf()).unwrap_or_default();
    std::fs::create_dir_all(&dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
    let tmp = format!("{path}.new");
    let mut f = std::fs::File::create(&tmp).map_err(|e| format!("create {tmp}: {e}"))?;
    f.write_all(st.render().as_bytes()).and_then(|_| f.sync_all()).map_err(|e| format!("write {tmp}: {e}"))?;
    drop(f);
    std::fs::rename(&tmp, &path).map_err(|e| format!("rename {tmp}: {e}"))?;
    if let Ok(d) = std::fs::File::open(&dir) {
        let _ = d.sync_all();
    }
    unsafe { libc::sync() };
    Ok(())
}

fn save_state(esp: bool, st: &BootState) {
    if esp {
        if let Err(e) = write_boot_state(st) {
            log(&format!("boot state not saved: {e}"));
        }
    }
}

fn print_fallback(f: &slot::Fallback) {
    say!("slot: fallback from={} to={} reason={}", f.from.name(), f.to.name(), f.reason);
    emit(Event::Slot {
        state: SlotState::Rollback,
        slot: f.to.name().into(),
        from: Some(f.from.name().into()),
        reason: Some(f.reason.into()),
        tries: None,
    });
    let _ = std::io::stdout().flush();
}

/// Step 31: the slot's dm-verity parameters come from its signed manifest on the ESP
/// (`allternit/manifest-<slot>.json` + `.sig`), checked with the public key baked into the
/// initramfs. A missing, unsigned or changed manifest fails the slot like a verity failure.
fn slot_verity(esp: bool, pubkey: Option<&[u8]>, s: Slot) -> Result<Verity, String> {
    let r = (|| {
        if !esp {
            return Err("no ESP, so no signed manifest".to_string());
        }
        let Some(pk) = pubkey else {
            return Err(format!("no public key at {} in the initramfs", manifest::PUBKEY_PATH));
        };
        let state = state_path();
        let dir = std::path::Path::new(&state).parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let jp = dir.join(format!("manifest-{}.json", s.name()));
        let sp = dir.join(format!("manifest-{}.sig", s.name()));
        let json = std::fs::read(&jp).map_err(|e| format!("read {}: {e}", jp.display()))?;
        let sig = std::fs::read(&sp).map_err(|e| format!("read {}: {e}", sp.display()))?;
        let m = manifest::verified(&json, &sig, pk)?;
        if m.slot != s.name() {
            return Err(format!("the manifest is for slot {}, not {}", m.slot, s.name()));
        }
        Ok(m)
    })();
    match r {
        Ok(m) => {
            say!("manifest: ok slot={} version={}", s.name(), m.version);
            let _ = std::io::stdout().flush();
            verity::for_slot(&m.verity_param(), s)
        }
        Err(e) => {
            say!("manifest: FAIL slot={} ({e})", s.name());
            let _ = std::io::stdout().flush();
            Err(format!("manifest: {e}"))
        }
    }
}

/// Report the UEFI Secure Boot state on the serial line (step 31). The kernel needs
/// CONFIG_EFIVAR_FS; a direct (non-UEFI) boot has no variable and prints "unknown".
fn report_secure_boot() {
    let _ = std::fs::create_dir_all(secureboot::EFIVARFS_MOUNT);
    let _ = sys_mount("efivarfs", secureboot::EFIVARFS_MOUNT, "efivarfs", 0, "");
    let state = std::fs::read(secureboot::VAR_PATH).ok().and_then(|b| secureboot::parse(&b));
    say!("{}", secureboot::line(state));
    let _ = std::io::stdout().flush();
}

/// Pick the slot from the ESP boot state (default: `allternit.slot=`), verify it, and switch
/// root into it. A slot that fails dm-verity, or an unconfirmed slot out of tries, makes PID 1
/// switch to the other slot once; if that one fails too the machine powers off.
/// No slot on the command line (direct boot without a disk): stay on the initramfs.
fn boot_slot(pubkey: Option<&[u8]>) -> Booted {
    let cmdline = std::fs::read_to_string("/proc/cmdline").unwrap_or_default();
    let Some(given) = verity::slot_named(&cmdline) else {
        log("no allternit.slot on the kernel command line: running from the initramfs");
        return Booted { slot: None, esp: false, confirmed_printed: false };
    };
    let Some(default) = Slot::parse(given) else { slot_fail(given, "unknown slot name") };
    let esp = mount_esp();
    let stored = if esp { read_boot_state() } else { None };
    let st = stored.unwrap_or_else(|| {
        log(&format!("no boot state: booting the default slot {}", default.name()));
        slot::known_good(default)
    });
    let plan = slot::plan(st);
    if let Some(f) = &plan.fallback {
        print_fallback(f);
    }
    if plan.state != st || stored.is_none() {
        save_state(esp, &plan.state);
    }
    say!(
        "slot: booting slot={} confirmed={} tries-left={}",
        plan.slot.name(),
        plan.state.confirmed as u8,
        plan.state.tries
    );
    emit(Event::Slot { state: SlotState::Booting, slot: plan.slot.name().into(), from: None, reason: None, tries: Some(plan.state.tries) });
    let mut cur = plan.slot;
    let mut switched = plan.fallback.is_some();
    loop {
        let opened = slot_verity(esp, pubkey, cur).and_then(|v| open_verity(&v));
        match opened {
            Ok(node) => {
                say!("verity: ok slot={}", cur.name());
                let _ = std::io::stdout().flush();
                match switch_root(&node) {
                    Ok(()) => log(&format!("root is slot {} ({node}, read-only)", cur.name())),
                    Err(e) => {
                        log(&format!("slot {}: switch root failed ({e}), powering off", cur.name()));
                        halt()
                    }
                }
                return Booted { slot: Some(cur), esp, confirmed_printed: false };
            }
            Err(e) => {
                say!("verity: FAIL slot={} ({e})", cur.name());
                if switched {
                    log("the other slot already failed this boot: no slot left, powering off");
                    halt()
                }
                let (f, next) = slot::after_verity_fail(cur);
                print_fallback(&f);
                save_state(esp, &next);
                cur = f.to;
                switched = true;
            }
        }
    }
}

/// The health check passed: record the running slot as confirmed.
fn confirm_slot(b: &mut Booted) {
    let Some(s) = b.slot else { return };
    if b.confirmed_printed {
        return;
    }
    if !b.esp {
        log(&format!("slot {} is healthy but there is no ESP boot state to record it in", s.name()));
        return;
    }
    match write_boot_state(&slot::known_good(s)) {
        Ok(()) => {
            b.confirmed_printed = true;
            say!("slot: confirmed slot={}", s.name());
            emit(Event::Slot { state: SlotState::Confirmed, slot: s.name().into(), from: None, reason: None, tries: None });
            let _ = std::io::stdout().flush();
        }
        Err(e) => log(&format!("slot {} not confirmed: {e}", s.name())),
    }
}

/// The disk layout is esp, system-a, system-b, state (partition 1..4), and PID 1 names them
/// /dev/vda1..4 (virtio-blk in the VM image). On a PC they are /dev/nvme0n1p1 or /dev/sda1,
/// so find them by GPT partition name (sysfs uevent PARTNAME) and make /dev/vdaN symlinks.
/// Does nothing when /dev/vda1 already exists (the VM), so the VM boot is unchanged. With
/// more than one disk carrying these names, the first one found wins (TODO: match the disk
/// the UKI was booted from, via the loader's LoaderDevicePartUUID EFI variable).
fn link_partition_aliases() {
    if std::path::Path::new("/dev/vda1").exists() {
        return;
    }
    const NAMES: [(&str, u32); 4] = [("esp", 1), ("system-a", 2), ("system-b", 3), ("state", 4)];
    let end = Instant::now() + Duration::from_secs(15);
    let mut linked = [false; 4];
    loop {
        if let Ok(rd) = std::fs::read_dir("/sys/class/block") {
            let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
            entries.sort();
            for dir in entries {
                let Ok(uevent) = std::fs::read_to_string(dir.join("uevent")) else { continue };
                let (mut partname, mut devname) = (None, None);
                for line in uevent.lines() {
                    if let Some(v) = line.strip_prefix("PARTNAME=") {
                        partname = Some(v.to_string());
                    } else if let Some(v) = line.strip_prefix("DEVNAME=") {
                        devname = Some(v.to_string());
                    }
                }
                let (Some(pn), Some(dn)) = (partname, devname) else { continue };
                for (i, (name, n)) in NAMES.iter().enumerate() {
                    if !linked[i] && pn == *name {
                        let alias = format!("/dev/vda{n}");
                        let target = format!("/dev/{dn}");
                        match std::os::unix::fs::symlink(&target, &alias) {
                            Ok(()) => {
                                log(&format!("partition {pn}: {alias} -> {target}"));
                                linked[i] = true;
                            }
                            Err(e) => log(&format!("symlink {alias} -> {target}: {e}")),
                        }
                    }
                }
            }
        }
        if linked.iter().all(|l| *l) || Instant::now() >= end {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    if !linked.iter().all(|l| *l) {
        log("not every partition (esp, system-a, system-b, state) was found by GPT name");
    }
}

pub fn run() {
    let _ = T0.set(Instant::now());
    mount_basics();
    console_setup();
    let (cold_ok, cold_bad) = coldplug();
    log(&format!("coldplug: wrote add to {cold_ok} uevent files ({cold_bad} failed)"));
    let granted = grant_device_files();
    log(&format!("coldplug: gave group video {granted} backlight/rfkill files"));
    report_secure_boot();
    link_partition_aliases();
    // Read the TEST ONLY state key (dev/CI images only) and the update public key while the
    // initramfs is the root.
    let release = std::path::Path::new(RELEASE_MARKER).exists();
    if release && std::path::Path::new(STATE_KEY).exists() {
        log("release image carries a TEST ONLY state key file: ignored");
    }
    let mut keys = StateKeys { test_key: if release { None } else { std::fs::read(STATE_KEY).ok() }, release };
    let pubkey = std::fs::read(manifest::PUBKEY_PATH).ok();
    let mut booted = boot_slot(pubkey.as_deref());
    let mut cfg = match std::fs::read_to_string(CONFIG_PATH) {
        Ok(t) => match config::parse(&t) {
            Ok(c) => c,
            Err(e) => {
                log(&format!("{CONFIG_PATH} invalid ({e}), using built-in table"));
                config::default_config()
            }
        },
        Err(_) => config::default_config(),
    };
    // Kernel command-line switches (Asterinas spike): allternit.state=none, allternit.model=PATH.
    if let Ok(cl) = std::fs::read_to_string("/proc/cmdline") {
        if allternit_init::cmdline::apply(&mut cfg, &cl) {
            log("kernel command line adjusted the service table");
        }
    }
    // CI only (step 161): allternit.test.crash=desktop makes `desktop` exit 1 at once. Ignored on
    // release images (and without allternit.ci=1).
    if let Ok(cl) = std::fs::read_to_string("/proc/cmdline") {
        if allternit_init::cmdline::test_crash_desktop(&cl, release) && allternit_init::cmdline::crash_desktop(&mut cfg) {
            log("ci: desktop replaced by a process that exits 1 (allternit.test.crash=desktop)");
        }
    }
    set_hostname(&cfg.hostname);
    let state_tmpfs = std::fs::read_to_string("/proc/cmdline")
        .map_or(false, |c| allternit_init::cmdline::state_tmpfs(&c));
    // tmpfs state is not a LUKS volume: state_mounted stays false so shutdown never closes one.
    let state_mounted = if state_tmpfs {
        mount_state_tmpfs(&cfg);
        false
    } else {
        mount_state(&cfg, &keys, booted.esp)
    };
    if let Some(k) = keys.test_key.as_mut() {
        k.fill(0);
    }
    prepare_run_dirs(&cfg);
    loopback_up();
    // Step 158: subscribers may connect from the first service on; earlier events (slot) wait
    // in the hub's history.
    start_events_socket();
    {
        let (mount, mounted) = (cfg.state_mount.clone(), state_mounted);
        if let Err(e) = std::thread::Builder::new().name("sampler".into()).spawn(move || sample_loop(mount, mounted)) {
            log(&format!("sampler thread: {e}"));
        }
    }

    unsafe {
        libc::signal(libc::SIGTERM, on_signal as usize);
        libc::signal(libc::SIGINT, on_signal as usize);
    }

    let order = config::order_services(&cfg.services).expect("validated at parse");
    let mut running: Vec<Running> = Vec::new();
    for &i in &order {
        let svc = &cfg.services[i];
        if svc.manual {
            log(&format!("{} is manual: not started at boot", svc.name));
            continue;
        }
        match spawn(svc) {
            Ok(pid) => {
                log(&format!("started {} (pid {pid}, uid {})", svc.name, svc.uid));
                running.push(Running { idx: i, pid, started: Instant::now() });
            }
            Err(e) => log(&format!("failed to start {}: {e}", svc.name)),
        }
        if svc.name == "authority" && !wait_for_socket(AUTH_SOCK, 5) {
            log("authority socket did not appear");
        }
    }

    if kernel_check() {
        log("kernel-check ok");
        say!("kernel-check ok");
        say!("{READY_LINE}");
        let _ = std::io::stdout().flush();
    } else {
        log("kernel-check FAILED, not printing READY");
    }

    start_control_socket();
    std::thread::spawn(watch_power_key);
    // CI only (plan step 141): the QEMU gates cannot reach init.sock, so the CI image asks for
    // one suspend 10 s after READY on its command line.
    let ci_suspend = std::fs::read_to_string("/proc/cmdline")
        .map(|c| allternit_init::cmdline::ci_suspend(&c))
        .unwrap_or(false);
    if ci_suspend {
        log("ci: suspending once, 10 s after READY");
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(10));
            set_action(Request::Suspend);
        });
    }

    // CI only (plan step 149): `allternit.ci.netupdate=<url>` (with allternit.ci=1) makes init run
    // the network update once after READY, then reboot into the new slot when it succeeds.
    let ci_netupdate = std::fs::read_to_string("/proc/cmdline")
        .ok()
        .and_then(|c| allternit_init::cmdline::ci_netupdate(&c));
    let mut respawn_at: Vec<(usize, Instant)> = Vec::new();
    // Step 158: services the heal loop stopped (never restarted until reboot), and a desktop
    // fallback in progress.
    let mut held: Vec<usize> = Vec::new();
    let mut fallback: Option<Fallback> = None;
    loop {
        match ACTION.swap(0, Ordering::SeqCst) {
            ACT_POWEROFF => shutdown(&running, state_mounted, &cfg, libc::RB_POWER_OFF),
            ACT_REBOOT => shutdown(&running, state_mounted, &cfg, libc::RB_AUTOBOOT),
            ACT_SUSPEND => suspend(ci_suspend),
            _ => {}
        }
        if STOP.load(Ordering::SeqCst) {
            shutdown(&running, state_mounted, &cfg, libc::RB_POWER_OFF);
        }
        for (pid, exit) in reap() {
            let Some(pos) = running.iter().position(|r| r.pid == pid) else {
                record_install_exit(pid, exit);
                continue;
            };
            let r = running.remove(pos);
            let svc = &cfg.services[r.idx];
            log(&format!("{} exited ({exit:?})", svc.name));
            if svc.name == HEALTH_SERVICE && exit.is_clean() {
                confirm_slot(&mut booted);
                // In the CI image the shell requests power-off on exit. Wait for the
                // updater here so PID 1 cannot power off or reap its child first.
                if let Some(base) = ci_netupdate.as_deref().filter(|_| booted.confirmed_printed) {
                    log(&format!("ci: network update from {base}"));
                    match Command::new("/usr/lib/allternit/allternit-update")
                        .args(["--fetch", "ci", "--base", base])
                        .status()
                    {
                        Ok(s) if s.success() => {
                            log("ci: network update installed, rebooting");
                            shutdown(&running, state_mounted, &cfg, libc::RB_AUTOBOOT);
                        }
                        Ok(s) => log(&format!("ci: network update did not install ({s})")),
                        Err(e) => log(&format!("ci: could not run allternit-update: {e}")),
                    }
                }
            }
            let action = if held.contains(&r.idx) { Action::Leave } else { config::on_exit(svc, exit) };
            let (code, signal) = match exit {
                Exit::Code(c) => (Some(c), None),
                Exit::Signal(n) => (None, Some(n)),
            };
            emit(Event::ServiceExit {
                name: svc.name.clone(),
                code,
                signal,
                uptime_ms: u64::try_from(r.started.elapsed().as_millis()).unwrap_or(u64::MAX),
                restart: action == Action::Restart,
            });
            match action {
                Action::PowerOff => {
                    shutdown(&running, state_mounted, &cfg, libc::RB_POWER_OFF);
                }
                Action::Restart => {
                    // Back off one second after a quick death to avoid a crash loop.
                    let delay = if r.started.elapsed() < Duration::from_secs(5) { 1 } else { 0 };
                    respawn_at.push((r.idx, Instant::now() + Duration::from_secs(delay)));
                }
                Action::Leave => {}
            }
        }
        let reqs: Vec<_> = std::mem::take(&mut *HEAL_REQS.lock().unwrap_or_else(|e| e.into_inner()));
        for tx in reqs {
            let _ = tx.try_send(begin_fallback(&cfg, &running, &mut held, &mut respawn_at, &mut fallback));
        }
        tick_fallback(&cfg, &mut running, &mut fallback);
        respawn_at.retain(|(i, _)| !held.contains(i));
        let now = Instant::now();
        let due: Vec<usize> = respawn_at.iter().filter(|(_, t)| *t <= now).map(|(i, _)| *i).collect();
        respawn_at.retain(|(_, t)| *t > now);
        for i in due {
            let svc = &cfg.services[i];
            match spawn(svc) {
                Ok(pid) => {
                    log(&format!("restarted {} (pid {pid})", svc.name));
                    running.push(Running { idx: i, pid, started: Instant::now() });
                    emit(Event::ServiceRestart { name: svc.name.clone(), pid, ok: true });
                }
                Err(e) => {
                    log(&format!("restart of {} failed: {e}", svc.name));
                    emit(Event::ServiceRestart { name: svc.name.clone(), pid: 0, ok: false });
                    respawn_at.push((i, Instant::now() + Duration::from_secs(5)));
                }
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
