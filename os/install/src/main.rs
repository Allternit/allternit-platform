//! allternit-install (plan step 142): copy the running AllternitOS medium onto an internal
//! disk. Linux only; the pure logic and its tests are in `disk.rs`.
//!
//!   allternit-install list [--allow-removable]
//!   allternit-install install --target /dev/X [--passphrase-fd N] [--person-proof-fd M] [--allow-removable]
//!   allternit-install auto                       (CI only, see below)
//!
//! `install` refuses the disk the system runs from, then, before writing anything, checks
//! every size, finds mkfs.ext4, reads the passphrase and asks os/authority to `admit`
//! `os.install:<disk>` with the person proof read from fd M (D10: a fresh, single-use device
//! passcode proof bound to this disk); only ALLOW proceeds. In the image PID 1 runs it as root
//! from the init.sock `install` verb and hands both descriptors over; neither secret is ever in
//! argv or the environment. Then it writes a fresh GPT (esp,
//! system-a, system-b, state; mkimage.sh's names and type GUIDs), copies the ESP and both
//! system slots byte for byte from the running medium (dm-verity root hashes and the signed
//! per-slot manifests stay valid), writes the boot state (the running slot, confirmed), and
//! makes a new LUKS2 state with a fresh random 64-byte volume key: one argon2id keyslot from
//! the passphrase, ext4 inside. Step 146: when `/dev/tpmrm0` exists, the volume key is then
//! sealed to the TPM under a PCR 7 policy (plus the NV rollback counter base) and the sealed
//! blob goes on the new ESP at `allternit/state.tpm2`; PID 1 unseals it at boot. The
//! passphrase keyslot stays as the recovery path; without a TPM it is the only one and the
//! console says so. It prints `install: done target=/dev/X`.
//!
//! CI only: with `allternit.install=auto` AND `allternit.ci=1` on the kernel command line,
//! the authority check is skipped and `auto` installs onto the only candidate disk with a
//! TEST ONLY keyslot passphrase. `allternit.install=` without `allternit.ci=1` is refused.
//!
//! The key and the passphrase are never printed.

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("allternit-install runs on Linux only");
    std::process::exit(1);
}

#[cfg(target_os = "linux")]
fn main() {
    sys::main();
}

#[cfg(target_os = "linux")]
mod sys {
    use allternit_init::luks;
    use allternit_init::slot::{self, BootState};
    use allternit_init::tpm;
    use allternit_init::verity::{self, Slot};
    use allternit_install::disk::{self, Admission, Layout, TargetFacts};
    use sha2::{Digest as _, Sha256};
    use std::ffi::CString;
    use std::fs::{self, File, OpenOptions};
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
    use std::os::unix::io::{AsRawFd, FromRawFd};
    use std::os::unix::net::UnixStream;
    use std::path::Path;
    use std::time::{Duration, Instant};

    const ESP_MOUNT: &str = slot::ESP_MOUNT;
    const WORK: &str = "/run/allternit-install";
    const DM_KEYSLOT: &str = "allternit-install-keyslot";
    const DM_STATE: &str = "allternit-install-state";
    /// TEST ONLY keyslot passphrase, used only by `auto` under `allternit.ci=1`.
    const CI_PASSPHRASE: &[u8] = b"allternit-ci-TEST-ONLY-install";
    const MKFS_DIRS: [&str; 4] = ["/usr/sbin", "/sbin", "/usr/bin", "/bin"];
    /// _IO(0x12, 95) and _IO(0x12, 97).
    const BLKRRPART: u64 = 0x125f;
    const BLKFLSBUF: u64 = 0x1261;
    const COPY_BUF: usize = 4 << 20;

    #[derive(PartialEq, Eq, Clone, Copy)]
    enum Cmd {
        List,
        Install,
        Auto,
    }

    struct Args {
        cmd: Cmd,
        target: Option<String>,
        passphrase_fd: Option<i32>,
        person_proof_fd: Option<i32>,
        allow_removable: bool,
    }

    fn usage() -> ! {
        eprintln!(
            "usage: allternit-install list [--allow-removable]\n\
             \x20      allternit-install install --target /dev/X [--passphrase-fd N] [--person-proof-fd M] [--allow-removable]\n\
             \x20      allternit-install auto   (CI only: needs allternit.install=auto allternit.ci=1)"
        );
        std::process::exit(2)
    }

    fn parse_args() -> Args {
        let mut it = std::env::args().skip(1);
        let cmd = match it.next().as_deref() {
            Some("list") => Cmd::List,
            Some("install") => Cmd::Install,
            Some("auto") => Cmd::Auto,
            _ => usage(),
        };
        let mut a = Args { cmd, target: None, passphrase_fd: None, person_proof_fd: None, allow_removable: false };
        while let Some(flag) = it.next() {
            match flag.as_str() {
                "--target" => a.target = Some(it.next().unwrap_or_else(|| usage())),
                "--passphrase-fd" => {
                    let v = it.next().unwrap_or_else(|| usage());
                    a.passphrase_fd = Some(v.parse::<i32>().unwrap_or_else(|_| usage()));
                }
                "--person-proof-fd" => {
                    let v = it.next().unwrap_or_else(|| usage());
                    a.person_proof_fd = Some(v.parse::<i32>().unwrap_or_else(|_| usage()));
                }
                "--allow-removable" => a.allow_removable = true,
                _ => usage(),
            }
        }
        a
    }

    pub fn main() {
        let a = parse_args();
        let r = match a.cmd {
            Cmd::List => list(a.allow_removable),
            Cmd::Install | Cmd::Auto => install(&a),
        };
        if let Err(e) = r {
            println!("install: FAIL {e}");
            let _ = std::io::stdout().flush();
            std::process::exit(1);
        }
    }

    // --- sysfs / procfs -----------------------------------------------------------------

    fn read_trim(path: &str) -> Option<String> {
        fs::read_to_string(path).ok().map(|s| s.trim().to_string())
    }

    fn sys_block_disks() -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir("/sys/block")
            .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        v.sort();
        v
    }

    fn disk_bytes(name: &str) -> u64 {
        read_trim(&format!("/sys/block/{name}/size")).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0) * 512
    }

    fn removable(name: &str) -> bool {
        read_trim(&format!("/sys/block/{name}/removable")).as_deref() == Some("1")
    }

    /// (partition name, partition number) under /sys/block/<disk>.
    fn partitions(disk: &str) -> Vec<(String, u32)> {
        let mut v = Vec::new();
        if let Ok(rd) = fs::read_dir(format!("/sys/block/{disk}")) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if let Some(n) = read_trim(&format!("/sys/block/{disk}/{name}/partition")).and_then(|s| s.parse().ok()) {
                    v.push((name, n));
                }
            }
        }
        v.sort();
        v
    }

    fn partname(disk: &str, part: &str) -> Option<String> {
        let uevent = fs::read_to_string(format!("/sys/block/{disk}/{part}/uevent")).ok()?;
        uevent.lines().find_map(|l| l.strip_prefix("PARTNAME=")).map(str::to_string)
    }

    /// The whole disks under block device `dev`: through device-mapper slaves (the dm-verity
    /// root) and from a partition to its disk.
    fn disks_of_dev(dev: (u32, u32), depth: u32) -> Vec<String> {
        if dev.0 == 0 || depth > 4 {
            return Vec::new();
        }
        let Ok(p) = fs::canonicalize(format!("/sys/dev/block/{}:{}", dev.0, dev.1)) else { return Vec::new() };
        let mut out = Vec::new();
        if let Ok(rd) = fs::read_dir(p.join("slaves")) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if let Some(d) = read_trim(&format!("/sys/class/block/{n}/dev")).and_then(|s| disk::parse_devnum(&s)) {
                    out.extend(disks_of_dev(d, depth + 1));
                }
            }
        }
        if !out.is_empty() || p.join("dm").exists() {
            return out;
        }
        let name = if p.join("partition").exists() { p.parent().and_then(|x| x.file_name()) } else { p.file_name() };
        if let Some(n) = name {
            out.push(n.to_string_lossy().into_owned());
        }
        out
    }

    fn dev_of_path(path: &str) -> Option<(u32, u32)> {
        let m = fs::metadata(path).ok()?;
        if !m.file_type().is_block_device() {
            return None;
        }
        Some(disk::split_dev(m.rdev()))
    }

    fn mountinfo() -> String {
        fs::read_to_string("/proc/self/mountinfo").unwrap_or_default()
    }

    /// The disks this system runs from: under `/` (the dm-verity slot), under the ESP mount,
    /// the /dev/vda1..4 partitions PID 1 uses (symlinks on a PC), and `root=` if given.
    fn boot_disks(mi: &str) -> Vec<String> {
        let mut devs = Vec::new();
        for mp in ["/", ESP_MOUNT] {
            if let Some(d) = disk::mountinfo_dev(mi, mp) {
                devs.push(d);
            }
        }
        for n in 1..=4 {
            if let Some(d) = dev_of_path(&format!("/dev/vda{n}")) {
                devs.push(d);
            }
        }
        let cmdline = fs::read_to_string("/proc/cmdline").unwrap_or_default();
        if let Some(d) = disk::cmdline_root(&cmdline).and_then(dev_of_path) {
            devs.push(d);
        }
        let mut out: Vec<String> = devs.into_iter().flat_map(|d| disks_of_dev(d, 0)).collect();
        out.sort();
        out.dedup();
        out
    }

    fn has_holders(dir: &Path) -> bool {
        fs::read_dir(dir.join("holders")).map(|mut r| r.next().is_some()).unwrap_or(false)
    }

    fn busy(name: &str, mounted: &[(u32, u32)]) -> bool {
        let base = Path::new("/sys/block").join(name);
        let is_mounted = |dir: &Path| {
            read_trim(&dir.join("dev").to_string_lossy()).and_then(|s| disk::parse_devnum(&s)).map_or(false, |d| mounted.contains(&d))
        };
        if has_holders(&base) || is_mounted(&base) {
            return true;
        }
        partitions(name).iter().any(|(p, _)| {
            let d = base.join(p);
            has_holders(&d) || is_mounted(&d)
        })
    }

    fn facts(name: &str, mounted: &[(u32, u32)]) -> TargetFacts {
        TargetFacts { name: name.to_string(), removable: removable(name), busy: busy(name, mounted) }
    }

    fn candidates(boot: &[String], mounted: &[(u32, u32)], allow_removable: bool) -> Vec<String> {
        sys_block_disks()
            .into_iter()
            .filter(|n| disk_bytes(n) > 0 && disk::check_target(&facts(n, mounted), boot, allow_removable).is_ok())
            .collect()
    }

    fn dev_size(path: &str) -> Result<u64, String> {
        let mut f = File::open(path).map_err(|e| format!("open {path}: {e}"))?;
        f.seek(SeekFrom::End(0)).map_err(|e| format!("size of {path}: {e}"))
    }

    fn mem_available_kib() -> u64 {
        fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|t| {
                t.lines()
                    .find_map(|l| l.strip_prefix("MemAvailable:"))
                    .and_then(|v| v.split_whitespace().next().and_then(|n| n.parse().ok()))
            })
            .unwrap_or(0)
    }

    fn rand_bytes(n: usize) -> Result<Vec<u8>, String> {
        let mut b = vec![0u8; n];
        File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).map_err(|e| format!("/dev/urandom: {e}"))?;
        Ok(b)
    }

    fn rand_array<const N: usize>() -> Result<[u8; N], String> {
        let mut a = [0u8; N];
        let mut v = rand_bytes(N)?;
        a.copy_from_slice(&v);
        v.fill(0);
        Ok(a)
    }

    // --- list ----------------------------------------------------------------------------

    fn list(allow_removable: bool) -> Result<(), String> {
        let mi = mountinfo();
        let boot = boot_disks(&mi);
        if boot.is_empty() {
            return Err("could not tell which disk is the running medium; listing nothing".into());
        }
        let mounted = disk::mounted_devs(&mi);
        for n in candidates(&boot, &mounted, allow_removable) {
            let model = read_trim(&format!("/sys/block/{n}/device/model")).unwrap_or_default();
            println!("{}", disk::list_line(&n, disk_bytes(&n), &model, removable(&n)));
        }
        Ok(())
    }

    // --- install -------------------------------------------------------------------------

    /// The running medium: its disk, ESP and both system slot partitions (/dev paths).
    struct Sources {
        disk: String,
        esp: String,
        sys_a: String,
        sys_b: String,
    }

    fn sources(mi: &str) -> Result<Sources, String> {
        let esp_dev = disk::mountinfo_dev(mi, ESP_MOUNT)
            .ok_or("no ESP mounted at /run/esp: not running from an AllternitOS disk")?;
        let p = fs::canonicalize(format!("/sys/dev/block/{}:{}", esp_dev.0, esp_dev.1))
            .map_err(|e| format!("sysfs for the ESP: {e}"))?;
        if !p.join("partition").exists() {
            return Err("the ESP mount is not a disk partition".into());
        }
        let part = p.file_name().map(|s| s.to_string_lossy().into_owned()).ok_or("ESP partition name")?;
        let disk = p.parent().and_then(|x| x.file_name()).map(|s| s.to_string_lossy().into_owned()).ok_or("ESP disk name")?;
        if partname(&disk, &part).as_deref() != Some("esp") {
            return Err(format!("/dev/{part} is mounted at /run/esp but its GPT name is not esp"));
        }
        let find = |want: &str| -> Result<String, String> {
            partitions(&disk)
                .into_iter()
                .find(|(p, _)| partname(&disk, p).as_deref() == Some(want))
                .map(|(p, _)| format!("/dev/{p}"))
                .ok_or_else(|| format!("no {want} partition on /dev/{disk}"))
        };
        Ok(Sources { esp: format!("/dev/{part}"), sys_a: find("system-a")?, sys_b: find("system-b")?, disk })
    }

    /// The slot `/` is mounted from (its dm name), else the active slot in the boot state.
    fn running_slot(mi: &str) -> Result<Slot, String> {
        if let Some((ma, mi_)) = disk::mountinfo_dev(mi, "/") {
            if let Some(name) = read_trim(&format!("/sys/dev/block/{ma}:{mi_}/dm/name")) {
                for s in [Slot::A, Slot::B] {
                    if name == s.dm_name() {
                        return Ok(s);
                    }
                }
            }
        }
        let text = fs::read_to_string(format!("{ESP_MOUNT}/{}", slot::STATE_FILE))
            .map_err(|e| format!("cannot tell the running slot (no dm root, boot state: {e})"))?;
        Ok(BootState::parse(&text)?.active)
    }

    fn find_mkfs() -> Result<String, String> {
        let path = std::env::var("PATH").unwrap_or_default();
        let dirs = path.split(':').filter(|d| !d.is_empty()).chain(MKFS_DIRS);
        for d in dirs {
            let p = format!("{d}/mkfs.ext4");
            if Path::new(&p).is_file() {
                return Ok(p);
            }
        }
        Err("mkfs.ext4 not found in this userland (PATH, /usr/sbin, /sbin, /usr/bin, /bin); the system image needs \
             e2fsprogs' mkfs.ext4 for the installer. Nothing was written."
            .into())
    }

    fn read_passphrase(fd: Option<i32>, adm: Admission) -> Result<Vec<u8>, String> {
        match fd {
            Some(fd) if fd >= 0 => {
                // SAFETY: the caller handed us this descriptor for the passphrase; we own it now.
                let f = unsafe { File::from_raw_fd(fd) };
                let mut buf = Vec::new();
                let r = f.take(4096).read_to_end(&mut buf);
                let p = disk::trim_passphrase(&buf).to_vec();
                buf.fill(0);
                r.map_err(|e| format!("read passphrase fd {fd}: {e}"))?;
                if p.len() < 8 {
                    return Err("the passphrase must be at least 8 bytes".into());
                }
                Ok(p)
            }
            Some(fd) => Err(format!("bad --passphrase-fd {fd}")),
            None if adm == Admission::CiAuto => {
                println!("install: keyslot passphrase is the CI TEST ONLY passphrase (allternit.ci=1)");
                Ok(CI_PASSPHRASE.to_vec())
            }
            None => Err("--passphrase-fd N is required: the passphrase is the recovery key of the new state \
                         (the TPM seal, when there is a TPM, comes on top of it)"
                .into()),
        }
    }

    /// The person proof PID 1 handed over on `--person-proof-fd` (D10).
    fn read_person_proof(fd: Option<i32>) -> Result<String, String> {
        match fd {
            Some(fd) if fd >= 0 => {
                // SAFETY: the caller handed us this descriptor for the proof; we own it now.
                let f = unsafe { File::from_raw_fd(fd) };
                let mut buf = Vec::new();
                f.take(1024).read_to_end(&mut buf).map_err(|e| format!("read person proof fd {fd}: {e}"))?;
                disk::parse_person_proof(&buf)
            }
            Some(fd) => Err(format!("bad --person-proof-fd {fd}")),
            None => Err("--person-proof-fd M is required: os/authority admits an install only on a device passcode \
                         proof for this disk"
                .into()),
        }
    }

    fn authority_check(target: &str, proof_fd: Option<i32>) -> Result<(), String> {
        let proof = read_person_proof(proof_fd)?;
        let sock = std::env::var("ALLTERNIT_AUTHORITY_SOCK").unwrap_or_else(|_| "/run/allternit/authority.sock".into());
        let id = format!("install-{}", std::process::id());
        let req = disk::authority_request(&id, target, &proof).to_string().into_bytes();
        let mut s = UnixStream::connect(&sock).map_err(|e| format!("authority {sock}: {e}; refusing"))?;
        s.set_read_timeout(Some(Duration::from_secs(30))).ok();
        s.write_all(&(req.len() as u32).to_be_bytes())
            .and_then(|_| s.write_all(&req))
            .map_err(|e| format!("authority write: {e}; refusing"))?;
        let mut len = [0u8; 4];
        s.read_exact(&mut len).map_err(|e| format!("authority read: {e}; refusing"))?;
        let n = u32::from_be_bytes(len) as usize;
        if n > 1 << 20 {
            return Err("authority frame too large; refusing".into());
        }
        let mut buf = vec![0u8; n];
        s.read_exact(&mut buf).map_err(|e| format!("authority read: {e}; refusing"))?;
        let resp: serde_json::Value = serde_json::from_slice(&buf).map_err(|e| format!("authority reply: {e}; refusing"))?;
        disk::authority_admits(&resp, &id)?;
        println!("install: authority ALLOW action={}", disk::install_action(target));
        Ok(())
    }

    fn install(a: &Args) -> Result<(), String> {
        if unsafe { libc::geteuid() } != 0 {
            return Err("must run as root".into());
        }
        let cmdline = fs::read_to_string("/proc/cmdline").unwrap_or_default();
        let adm = disk::admission(&cmdline)?;
        if a.cmd == Cmd::Auto && adm != Admission::CiAuto {
            return Err("auto is CI only: it needs allternit.install=auto and allternit.ci=1 on the kernel command line".into());
        }
        let mi = mountinfo();
        let boot = boot_disks(&mi);
        let mounted = disk::mounted_devs(&mi);
        let target = match (&a.target, a.cmd) {
            (Some(t), _) => {
                let canon = fs::canonicalize(t).map_err(|e| format!("{t}: {e}"))?;
                disk::disk_name(&canon.to_string_lossy())?.to_string()
            }
            (None, Cmd::Auto) => {
                let c = candidates(&boot, &mounted, a.allow_removable);
                if c.len() != 1 {
                    return Err(format!("auto: want exactly one target disk, found {}: {c:?}", c.len()));
                }
                c[0].clone()
            }
            (None, _) => return Err("--target /dev/X is required".into()),
        };
        if !Path::new("/sys/block").join(&target).is_dir() {
            return Err(format!("/dev/{target} is not a whole disk"));
        }
        disk::check_target(&facts(&target, &mounted), &boot, a.allow_removable)?;
        let src = sources(&mi)?;
        if src.disk == target || !boot.contains(&src.disk) {
            return Err(format!("source disk {} and target {target} do not check out; refusing", src.disk));
        }
        let running = running_slot(&mi)?;
        let (esp_b, a_b, b_b) = (dev_size(&src.esp)?, dev_size(&src.sys_a)?, dev_size(&src.sys_b)?);
        let tdev = format!("/dev/{target}");
        let sector = read_trim(&format!("/sys/block/{target}/queue/logical_block_size"))
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(512);
        let tbytes = dev_size(&tdev)?;
        if tbytes != disk_bytes(&target) {
            return Err(format!("{tdev}: device size {tbytes} does not match sysfs {}; refusing", disk_bytes(&target)));
        }
        let layout = disk::plan_layout(tbytes, sector, esp_b, a_b, b_b)?;
        let mkfs = find_mkfs()?;
        let mut pass = read_passphrase(a.passphrase_fd, adm)?;
        let kdf = disk::kdf_params(mem_available_kib());
        let admitted = match adm {
            Admission::Authority => authority_check(&target, a.person_proof_fd),
            Admission::CiAuto => {
                println!("install: authority check skipped (CI only: allternit.install=auto + allternit.ci=1)");
                Ok(())
            }
        };
        if let Err(e) = admitted {
            pass.fill(0);
            return Err(e);
        }
        println!(
            "install: writing target={tdev} from=/dev/{} slot={} (esp {esp_b}, system-a {a_b}, system-b {b_b}, state {} bytes)",
            src.disk,
            running.name(),
            layout.bytes(3)
        );
        let _ = std::io::stdout().flush();
        let r = write_disk(&tdev, &target, &layout, &src, running, &mkfs, &pass, kdf);
        pass.fill(0);
        cleanup();
        if let Err(e) = r {
            return Err(format!("{e} ({tdev} is partly written and will not boot; run the install again)"));
        }
        unsafe { libc::sync() };
        println!("install: done target={tdev}");
        Ok(())
    }

    /// Best effort, on success and failure: drop our dm devices and the ESP mount.
    fn cleanup() {
        dm_remove(DM_KEYSLOT);
        dm_remove(DM_STATE);
        let mnt = CString::new(format!("{WORK}/esp")).unwrap();
        unsafe { libc::umount2(mnt.as_ptr(), libc::MNT_DETACH) };
    }

    #[allow(clippy::too_many_arguments)]
    fn write_disk(
        tdev: &str,
        target: &str,
        layout: &Layout,
        src: &Sources,
        running: Slot,
        mkfs: &str,
        pass: &[u8],
        kdf: disk::KdfParams,
    ) -> Result<(), String> {
        let uniques = [
            disk::random_guid(rand_array()?),
            disk::random_guid(rand_array()?),
            disk::random_guid(rand_array()?),
            disk::random_guid(rand_array()?),
        ];
        let g = disk::gpt(layout, disk::random_guid(rand_array()?), uniques)?;
        let total = layout.total_sectors * layout.sector;
        {
            let mut f = OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_EXCL)
                .open(tdev)
                .map_err(|e| format!("open {tdev} exclusively: {e}"))?;
            zero_range(&mut f, 0, disk::ALIGN)?;
            zero_range(&mut f, total - disk::ALIGN, disk::ALIGN)?;
            write_at(&mut f, 0, &g.primary)?;
            write_at(&mut f, g.backup_offset, &g.backup)?;
            f.sync_all().map_err(|e| format!("sync {tdev}: {e}"))?;
            let first = blk_ioctl(&f, BLKRRPART);
            drop(f);
            if let Err(e1) = first {
                let f = File::open(tdev).map_err(|e| format!("open {tdev}: {e}"))?;
                blk_ioctl(&f, BLKRRPART).map_err(|e2| format!("re-read partition table of {tdev}: {e1}; retry: {e2}"))?;
            }
        }
        println!("install: gpt written (esp, system-a, system-b, state)");
        let mut parts = Vec::with_capacity(4);
        for i in 0..4 {
            parts.push(wait_partition(target, i, layout.bytes(i))?);
        }
        copy_partition("esp", &src.esp, &parts[0])?;
        copy_partition("system-a", &src.sys_a, &parts[1])?;
        copy_partition("system-b", &src.sys_b, &parts[2])?;
        let (sealing, blob) = make_state(&parts[3], mkfs, pass, kdf)?;
        write_esp(&parts[0], running, blob.as_deref())?;
        println!("{}", disk::sealing_line(&sealing));
        Ok(())
    }

    fn blk_ioctl(f: &File, req: u64) -> Result<(), String> {
        let rc = unsafe { libc::ioctl(f.as_raw_fd(), req as _, 0) };
        if rc == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error().to_string())
        }
    }

    fn write_at(f: &mut File, off: u64, data: &[u8]) -> Result<(), String> {
        f.seek(SeekFrom::Start(off)).and_then(|_| f.write_all(data)).map_err(|e| format!("write at {off}: {e}"))
    }

    fn zero_range(f: &mut File, off: u64, len: u64) -> Result<(), String> {
        let zeros = vec![0u8; 1 << 20];
        f.seek(SeekFrom::Start(off)).map_err(|e| format!("seek {off}: {e}"))?;
        let mut left = len;
        while left > 0 {
            let n = left.min(zeros.len() as u64) as usize;
            f.write_all(&zeros[..n]).map_err(|e| format!("zero at {}: {e}", off + len - left))?;
            left -= n as u64;
        }
        Ok(())
    }

    /// Wait for partition `i + 1` of `disk` after the re-read; its GPT name and size must be
    /// what we wrote, or nothing more is written.
    fn wait_partition(disk: &str, i: usize, want: u64) -> Result<String, String> {
        let end = Instant::now() + Duration::from_secs(15);
        let no = i as u32 + 1;
        loop {
            if let Some((p, _)) = partitions(disk).into_iter().find(|(_, n)| *n == no) {
                let node = format!("/dev/{p}");
                if dev_of_path(&node).is_some() {
                    let name = partname(disk, &p).unwrap_or_default();
                    if name != disk::PART_NAMES[i] {
                        return Err(format!("{node}: GPT name after re-read is {name:?}, want {}", disk::PART_NAMES[i]));
                    }
                    let got = dev_size(&node)?;
                    if got != want {
                        return Err(format!("{node}: {got} bytes after re-read, want {want}; refusing"));
                    }
                    return Ok(node);
                }
            }
            if Instant::now() >= end {
                return Err(format!("partition {no} of /dev/{disk} did not appear after the re-read"));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn sha256_dev(path: &str, bytes: u64) -> Result<Vec<u8>, String> {
        let mut f = File::open(path).map_err(|e| format!("open {path}: {e}"))?;
        let mut buf = vec![0u8; COPY_BUF];
        let mut h = Sha256::new();
        let mut done = 0u64;
        while done < bytes {
            let n = (bytes - done).min(COPY_BUF as u64) as usize;
            f.read_exact(&mut buf[..n]).map_err(|e| format!("read {path} at {done}: {e}"))?;
            h.update(&buf[..n]);
            done += n as u64;
        }
        Ok(h.finalize().to_vec())
    }

    /// Raw copy of a whole partition (same size only), then a read-back sha256 check.
    fn copy_partition(name: &str, src: &str, dst: &str) -> Result<(), String> {
        let (sb, db) = (dev_size(src)?, dev_size(dst)?);
        disk::check_copy(name, sb, db)?;
        let mut s = File::open(src).map_err(|e| format!("open {src}: {e}"))?;
        let mut d = OpenOptions::new().write(true).open(dst).map_err(|e| format!("open {dst}: {e}"))?;
        let mut buf = vec![0u8; COPY_BUF];
        let mut h = Sha256::new();
        let mut done = 0u64;
        while done < sb {
            let n = (sb - done).min(COPY_BUF as u64) as usize;
            s.read_exact(&mut buf[..n]).map_err(|e| format!("read {src} at {done}: {e}"))?;
            h.update(&buf[..n]);
            d.write_all(&buf[..n]).map_err(|e| format!("write {dst} at {done}: {e}"))?;
            done += n as u64;
        }
        d.sync_all().map_err(|e| format!("sync {dst}: {e}"))?;
        let _ = blk_ioctl(&d, BLKFLSBUF);
        drop(d);
        if sha256_dev(dst, sb)? != h.finalize().to_vec() {
            return Err(format!("partition {name}: read-back of {dst} does not match {src}"));
        }
        println!("install: copied {name} {src} -> {dst} ({sb} bytes, read-back ok)");
        Ok(())
    }

    fn mount_vfat(dev: &str, at: &str) -> Result<(), String> {
        fs::create_dir_all(at).map_err(|e| format!("mkdir {at}: {e}"))?;
        let (s, t, fstype) = (CString::new(dev).unwrap(), CString::new(at).unwrap(), CString::new("vfat").unwrap());
        let rc = unsafe { libc::mount(s.as_ptr(), t.as_ptr(), fstype.as_ptr(), 0, std::ptr::null()) };
        if rc == 0 {
            Ok(())
        } else {
            Err(format!("mount {dev} (vfat) at {at}: {}", std::io::Error::last_os_error()))
        }
    }

    /// Replace `path` with `data`: temp file, fsync, rename.
    fn replace_file(path: &str, data: &[u8]) -> Result<(), String> {
        let tmp = format!("{path}.tmp");
        let mut f = File::create(&tmp).map_err(|e| format!("create {tmp}: {e}"))?;
        f.write_all(data).and_then(|_| f.sync_all()).map_err(|e| format!("write {tmp}: {e}"))?;
        fs::rename(&tmp, path).map_err(|e| format!("rename {tmp}: {e}"))?;
        if let Some(dir) = Path::new(path).parent() {
            if let Ok(d) = File::open(dir) {
                let _ = d.sync_all();
            }
        }
        Ok(())
    }

    /// On the new ESP: the boot state (running slot, confirmed) and the TPM-sealed state key
    /// (`allternit/state.tpm2`, step 146; removed when there is none, so a copied blob from
    /// the source ESP can never stand in). A live medium can carry the UKI for the installed
    /// disk at `allternit/install/BOOTX64.EFI`; it replaces the live UKI.
    fn write_esp(esp: &str, running: Slot, sealed: Option<&[u8]>) -> Result<(), String> {
        let mnt = format!("{WORK}/esp");
        mount_vfat(esp, &mnt)?;
        let r = (|| -> Result<(), String> {
            replace_file(&format!("{mnt}/{}", slot::STATE_FILE), disk::install_bootstate(running).as_bytes())?;
            let blob_path = format!("{mnt}/{}", disk::STATE_TPM2);
            match sealed {
                Some(b) => {
                    fs::create_dir_all(format!("{mnt}/allternit")).map_err(|e| format!("mkdir allternit on the ESP: {e}"))?;
                    replace_file(&blob_path, b)?;
                }
                None => match fs::remove_file(&blob_path) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("remove {blob_path}: {e}")),
                    _ => {}
                },
            }
            let staged = format!("{mnt}/allternit/install/BOOTX64.EFI");
            if Path::new(&staged).is_file() {
                let uki = fs::read(&staged).map_err(|e| format!("read {staged}: {e}"))?;
                replace_file(&format!("{mnt}/EFI/BOOT/BOOTX64.EFI"), &uki)?;
                println!("install: installed UKI from allternit/install/BOOTX64.EFI");
            }
            Ok(())
        })();
        let t = CString::new(mnt.as_str()).unwrap();
        let rc = unsafe { libc::umount2(t.as_ptr(), 0) };
        r?;
        if rc != 0 {
            return Err(format!("umount {mnt}: {}", std::io::Error::last_os_error()));
        }
        println!("install: boot state active={} confirmed=1", running.name());
        Ok(())
    }

    // --- device-mapper (same calls as PID 1's linux.rs) -----------------------------------

    fn mknod_dev(path: &str, kind: libc::mode_t, major: u32, minor: u32) -> Result<(), String> {
        let _ = fs::remove_file(path);
        let p = CString::new(path).unwrap();
        let rc = unsafe { libc::mknod(p.as_ptr(), kind | 0o600, libc::makedev(major, minor)) };
        if rc == 0 {
            Ok(())
        } else {
            Err(format!("mknod {path}: {}", std::io::Error::last_os_error()))
        }
    }

    fn dm_control() -> Result<File, String> {
        let open = |p: &str| OpenOptions::new().read(true).write(true).open(p);
        if let Ok(f) = open("/dev/mapper/control") {
            return Ok(f);
        }
        let _ = fs::create_dir_all("/dev/mapper");
        mknod_dev("/dev/mapper/control", libc::S_IFCHR, 10, 236)?;
        open("/dev/mapper/control").map_err(|e| format!("device-mapper control: {e}"))
    }

    fn dm_call(ctl: &File, nr: u32, buf: &mut [u8]) -> Result<(), String> {
        let rc = unsafe { libc::ioctl(ctl.as_raw_fd(), verity::dm_ioctl_request(nr) as _, buf.as_mut_ptr()) };
        if rc == 0 {
            Ok(())
        } else {
            Err(format!("dm ioctl {nr}: {}", std::io::Error::last_os_error()))
        }
    }

    /// Create, load and resume a read-write dm device. `params` holds a key: it and the ioctl
    /// buffer are zeroed whatever happens.
    fn dm_create(name: &str, sectors: u64, target: &str, params: String) -> Result<String, String> {
        let mut params = params.into_bytes();
        let r = dm_create_inner(name, sectors, target, &params);
        params.fill(0);
        r
    }

    fn dm_create_inner(name: &str, sectors: u64, target: &str, params: &[u8]) -> Result<String, String> {
        let p = std::str::from_utf8(params).map_err(|e| e.to_string())?;
        let ctl = dm_control()?;
        dm_call(&ctl, verity::DM_DEV_CREATE, &mut verity::dm_buffer(name, 0, None)?)?;
        let loaded = verity::dm_buffer(name, 0, Some((sectors, target, p))).and_then(|mut b| {
            let r = dm_call(&ctl, verity::DM_TABLE_LOAD, &mut b);
            b.fill(0);
            r
        });
        if let Err(e) = loaded {
            dm_remove(name);
            return Err(format!("dm table load: {e}"));
        }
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

    fn dm_remove(name: &str) {
        if let (Ok(ctl), Ok(mut b)) = (dm_control(), verity::dm_buffer(name, 0, None)) {
            let _ = dm_call(&ctl, verity::DM_DEV_REMOVE, &mut b);
        }
        let _ = fs::remove_file(format!("/dev/mapper/{name}"));
    }

    // --- LUKS2 state ---------------------------------------------------------------------

    /// New LUKS2 state on `part`: fresh random volume key, header (two copies), keyslot 0
    /// (AF-split key encrypted under the argon2id key, written through dm-crypt and read back),
    /// then ext4 inside through dm-crypt with the volume key.
    /// Step 146: once the state is written, the volume key is sealed to the TPM (if any);
    /// returns what happened and the encoded blob for the ESP.
    fn make_state(part: &str, mkfs: &str, pass: &[u8], kdf: disk::KdfParams) -> Result<(disk::Sealing, Option<Vec<u8>>), String> {
        let dev_bytes = dev_size(part)?;
        let mut vk = rand_bytes(disk::KEY_BYTES)?;
        let r = make_state_with(part, dev_bytes, mkfs, pass, kdf, &vk).map(|_| seal_state_key(&vk));
        vk.fill(0);
        r
    }

    /// Seal `vk` under PCR 7 (and the NV counter base). No TPM or a TPM error: passphrase only.
    fn seal_state_key(vk: &[u8]) -> (disk::Sealing, Option<Vec<u8>>) {
        if !Path::new(tpm::DEVICE).exists() {
            return (disk::Sealing::NoTpm, None);
        }
        let sealed = tpm::Device::open().and_then(|mut dev| {
            let nonce = rand_bytes(32).map_err(tpm::Error::Io)?;
            tpm::seal_key(&mut dev, vk, &nonce)
        });
        match sealed {
            Ok((blob, counter)) => (disk::Sealing::Sealed { counter }, Some(blob.encode())),
            Err(e) => (disk::Sealing::Failed(e.to_string()), None),
        }
    }

    fn make_state_with(part: &str, dev_bytes: u64, mkfs: &str, pass: &[u8], kdf: disk::KdfParams, vk: &[u8]) -> Result<(), String> {
        let kdf_salt: [u8; 32] = rand_array()?;
        let p = disk::Luks2Params {
            uuid: disk::uuid_string(rand_array()?),
            volume_key: vk,
            digest_salt: rand_array()?,
            digest_iterations: disk::DIGEST_ITERATIONS,
            kdf_salt,
            kdf,
            hdr_salts: [rand_array()?, rand_array()?],
        };
        let hdr = disk::luks2_header(&p)?;
        let primary = &hdr[..disk::LUKS_HDR_SIZE];
        luks::verify_key(primary, vk)?;
        let seg = luks::parse(primary)?;

        // Header area: zero the first 16 MiB (old signatures, keyslots), then both copies.
        {
            let mut f = OpenOptions::new().write(true).open(part).map_err(|e| format!("open {part}: {e}"))?;
            zero_range(&mut f, 0, disk::LUKS_DATA_OFFSET)?;
            write_at(&mut f, 0, &hdr)?;
            f.sync_all().map_err(|e| format!("sync {part}: {e}"))?;
        }

        // Keyslot 0.
        let mut slot_key = disk::derive_slot_key(pass, &kdf_salt, kdf)?;
        let mut random = rand_bytes(disk::KEY_BYTES * (disk::STRIPES - 1))?;
        let split = disk::af_split(vk, disk::STRIPES, &random);
        random.fill(0);
        let mut material = split?;
        material.resize(disk::AREA_SIZE as usize, 0);
        let (sectors, params) = disk::keyslot_table(part, &slot_key);
        slot_key.fill(0);
        let written = dm_create(DM_KEYSLOT, sectors, "crypt", params).and_then(|node| {
            let mut f = OpenOptions::new().read(true).write(true).open(&node).map_err(|e| format!("open {node}: {e}"))?;
            f.write_all(&material).and_then(|_| f.sync_all()).map_err(|e| format!("write keyslot: {e}"))?;
            let _ = blk_ioctl(&f, BLKFLSBUF);
            let mut back = vec![0u8; disk::KEY_BYTES * disk::STRIPES];
            f.seek(SeekFrom::Start(0)).and_then(|_| f.read_exact(&mut back)).map_err(|e| format!("read keyslot: {e}"))?;
            let merged = disk::af_merge(&back, disk::KEY_BYTES, disk::STRIPES);
            back.fill(0);
            let mut merged = merged?;
            let same = merged.as_slice() == vk;
            merged.fill(0);
            if same {
                Ok(())
            } else {
                Err("keyslot read-back does not give the volume key".to_string())
            }
        });
        material.fill(0);
        dm_remove(DM_KEYSLOT);
        written?;
        println!("install: state luks2 keyslot 0 (argon2id, memory {} KiB) ok", kdf.memory_kib);

        // ext4 inside, through dm-crypt with the volume key.
        let (sectors, params) = seg.table(part, dev_bytes, vk)?;
        let node = dm_create(DM_STATE, sectors, "crypt", params)?;
        let st = std::process::Command::new(mkfs).args(["-q", "-F", "-L", "state", &node]).status();
        let made = match st {
            Ok(s) if s.success() => {
                let mut start = vec![0u8; 2048];
                let ok = File::open(&node).and_then(|mut f| f.read_exact(&mut start)).is_ok() && luks::has_ext4_magic(&start);
                if ok {
                    Ok(())
                } else {
                    Err("no ext4 superblock behind dm-crypt after mkfs.ext4".to_string())
                }
            }
            Ok(s) => Err(format!("{mkfs} failed: {s}")),
            Err(e) => Err(format!("run {mkfs}: {e}")),
        };
        unsafe { libc::sync() };
        dm_remove(DM_STATE);
        made?;
        println!("install: state luks2 + ext4 ok (fresh volume key)");
        Ok(())
    }
}
